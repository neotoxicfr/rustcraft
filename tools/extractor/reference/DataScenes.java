import it.unimi.dsi.fastutil.ints.Int2ObjectMaps;
import java.io.PrintWriter;
import java.lang.reflect.Field;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Comparator;
import java.util.List;
import java.util.Set;
import java.util.StringJoiner;
import java.util.TreeSet;
import java.util.function.IntSupplier;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.nbt.ByteArrayTag;
import net.minecraft.nbt.ByteTag;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.DoubleTag;
import net.minecraft.nbt.EndTag;
import net.minecraft.nbt.FloatTag;
import net.minecraft.nbt.IntArrayTag;
import net.minecraft.nbt.IntTag;
import net.minecraft.nbt.ListTag;
import net.minecraft.nbt.LongArrayTag;
import net.minecraft.nbt.LongTag;
import net.minecraft.nbt.NbtOps;
import net.minecraft.nbt.ShortTag;
import net.minecraft.nbt.StringTag;
import net.minecraft.nbt.Tag;
import net.minecraft.network.HashedStack;
import net.minecraft.network.protocol.game.ServerboundContainerButtonClickPacket;
import net.minecraft.network.protocol.game.ServerboundContainerClickPacket;
import net.minecraft.network.protocol.game.ServerboundContainerClosePacket;
import net.minecraft.network.protocol.game.ServerboundInteractPacket;
import net.minecraft.network.protocol.game.ServerboundRenameItemPacket;
import net.minecraft.network.protocol.game.ServerboundUseItemOnPacket;
import net.minecraft.network.protocol.game.ServerboundUseItemPacket;
import net.minecraft.resources.RegistryOps;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.server.level.ServerPlayer;
import net.minecraft.server.network.ServerGamePacketListenerImpl;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.ExperienceOrb;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.item.ItemEntity;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.entity.projectile.FishingHook;
import net.minecraft.world.inventory.AbstractContainerMenu;
import net.minecraft.world.inventory.ContainerInput;
import net.minecraft.world.inventory.DataSlot;
import net.minecraft.world.inventory.Slot;
import net.minecraft.world.item.ItemStack;
import net.minecraft.util.RandomSource;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.Vec3;

/**
 * The words of a scene about items: what the player's client does in a menu or to a block, and draws made again and
 * again from known seeds. {@code tools/compare/reference.py} describes them; {@code compare_data.rs} is our side.
 */
final class DataScenes {
    /** Plays a line of the scene. */
    interface Script {
        void play(String line) throws Exception;
    }

    private final MinecraftServer server;
    private final ServerGamePacketListenerImpl client;
    private final PrintWriter out;
    private final IntSupplier tick;
    private final Script script;
    private final RegistryOps<Tag> written;
    /** Number of the last entity before the draw. */
    private int mark;
    private final StringBuilder read = new StringBuilder();
    private int sequence;

    DataScenes(MinecraftServer server, ServerGamePacketListenerImpl client, PrintWriter out, IntSupplier tick, Script script) {
        this.server = server;
        this.client = client;
        this.out = out;
        this.tick = tick;
        this.script = script;
        written = server.registryAccess().createSerializationContext(NbtOps.INSTANCE);
    }

    /** False if the line is not one of these words. */
    boolean play(String line) throws Exception {
        String[] w = line.split("\\s+");
        ServerPlayer player = client.player;
        AbstractContainerMenu menu = player.containerMenu;
        switch (w[0]) {
            case "rolls" -> {
                String[] head = head(line, 4);
                rolls(head[1], head[2], number(head[3]), "", actions(line));
            }
            case "states" -> {
                String[] head = head(line, 5);
                for (int id = number(head[3]); id <= number(head[4]); id++) {
                    BlockState state = Block.BLOCK_STATE_REGISTRY.byId(id);
                    if (state == null) break;
                    String block = BuiltInRegistries.BLOCK.getKey(state.getBlock()).getPath(), text = RefServer.text(state);
                    rolls(head[1] + "/" + block, text.substring(10), number(head[2]), text, actions(line));
                }
            }
            case "useon" -> client.handleUseItemOn(new ServerboundUseItemOnPacket(InteractionHand.MAIN_HAND, top(at(w, 1)), ++sequence));
            case "use" -> client.handleUseItem(new ServerboundUseItemPacket(
                InteractionHand.values()[List.of("main", "off").indexOf(w[1])], ++sequence, player.getYRot(), player.getXRot()));
            case "interact" -> client.handleInteract(
                new ServerboundInteractPacket(mark + number(w[1]), InteractionHand.MAIN_HAND, new Vec3(0, 0.5, 0), false));
            case "break" -> player.gameMode.destroyBlock(at(w, 1));
            case "put" -> {
                String[] head = line.split("\\s+", 3);
                script.play("item replace entity @a hotbar.8 with " + head[2]);
                click(menu, number(w[1]), 8, ContainerInput.SWAP);
            }
            case "click" -> click(menu, number(w[1]), number(w[2]), ContainerInput.values()[number(w[3])]);
            case "button" -> client.handleContainerButtonClick(new ServerboundContainerButtonClickPacket(menu.containerId, number(w[1])));
            case "rename" -> client.handleRenameItem(new ServerboundRenameItemPacket(line.substring("rename".length()).trim()));
            case "close" -> client.handleContainerClose(new ServerboundContainerClosePacket(menu.containerId));
            case "xpseed" -> XP_SEED.setInt(player, number(w[1]));
            case "show" -> {
                if (w.length == 1) read.append(" | ").append(shown(player, menu));
                else line(w[1], w[2], 0, 0, shown(player, menu));
            }
            case "contents" -> line(w[1], w[2], 0, 0, contents(at(w, 3)));
            case "read" -> read.append(" at ").append(contents(at(w, 1)));
            case "drawn" -> read.append(" next ").append(player.level().getRandom().nextInt());
            case "bob" -> {
                ((RandomSource) RANDOM.get(player.fishing)).setSeed(player.level().getRandom().nextInt());
                player.fishing.snapTo(Double.parseDouble(w[1]), Double.parseDouble(w[2]), Double.parseDouble(w[3]));
                player.fishing.setDeltaMovement(Vec3.ZERO);
            }
            case "bite" -> {
                int waited = 0;
                for (; waited < number(w[1]) && player.fishing != null && NIBBLE.getInt(player.fishing) <= 0; waited++) script.play("settle 1");
                read.append(" waited ").append(waited);
            }
            default -> {
                return false;
            }
        }
        return true;
    }

    private static final Field XP_SEED = RefServer.field(Player.class, "enchantmentSeed");
    private static final Field ORBS = RefServer.field(ExperienceOrb.class, "count");
    private static final Field NIBBLE = RefServer.field(FishingHook.class, "nibble");
    private static final Field RANDOM = RefServer.field(Entity.class, "random");
    private static final Field DATA = RefServer.field(AbstractContainerMenu.class, "dataSlots");

    private static String[] head(String line, int count) {
        String[] w = line.split("\\|", 2)[0].trim().split("\\s+");
        if (w.length != count || !line.contains(" | ")) throw new IllegalArgumentException(count - 1 + " words, then | and actions expected");
        return w;
    }

    private static List<String> actions(String line) {
        return Arrays.stream(line.split(" \\| ", 2)[1].split(" ; ")).map(String::trim).toList();
    }

    private static int number(String word) {
        return Integer.parseInt(word);
    }

    private static BlockPos at(String[] w, int from) {
        return new BlockPos(number(w[from]), number(w[from + 1]), number(w[from + 2]));
    }

    /** The middle of the face above. */
    private static BlockHitResult top(BlockPos p) {
        return new BlockHitResult(Vec3.atCenterOf(p).add(0, 0.5, 0), Direction.UP, p, false);
    }

    private void click(AbstractContainerMenu menu, int slot, int button, ContainerInput how) {
        client.handleContainerClick(new ServerboundContainerClickPacket(
            menu.containerId, menu.getStateId(), (short) slot, (byte) button, how, Int2ObjectMaps.emptyMap(), HashedStack.EMPTY));
    }

    /** The same actions drawn from the seeds 1 to `count`: what each one brings into the world, a line for
     * those which follow each other and bring the same. */
    private void rolls(String field, String name, int count, String state, List<String> actions) throws Exception {
        String last = null;
        int first = 1;
        for (int n = 1; n <= count; n++) {
            FixedSeeds.restart(n);
            for (ServerLevel level : server.getAllLevels()) level.getRandom().setSeed(n);
            client.player.getRandom().setSeed(n);
            server.getRandomSequences().clear();
            server.getRandomSequences().setSeedDefaults(n, false, true);
            mark = RefServer.lastEntity();
            read.setLength(0);
            for (String action : actions) script.play(action.replace("%n", Integer.toString(n)).replace("%s", state));
            String value = brought() + read;
            if (!value.equals(last)) {
                if (last != null) line(field, name, first, n - 1, last);
                last = value;
                first = n;
            }
        }
        if (last != null) line(field, name, first, count, last);
    }

    /** What entered the world since the mark, then taken out of it: the items in their order, the experience, the
     * other entities. */
    private String brought() throws IllegalAccessException {
        List<Entity> all = since();
        StringJoiner items = new StringJoiner(" ");
        items.setEmptyValue("nothing");
        int xp = 0;
        for (Entity e : all) {
            // An item entity which holds nothing goes away before anybody sees it.
            if (e instanceof ItemEntity i) {
                if (!i.getItem().isEmpty()) items.add(text(i.getItem()));
            } else if (e instanceof ExperienceOrb o) xp += o.getValue() * ORBS.getInt(o);
            // One which is dying is out of the game already.
            else if (!(e instanceof LivingEntity l) || l.isAlive()) items.add("(" + BuiltInRegistries.ENTITY_TYPE.getKey(e.getType()).getPath() + ")");
            e.discard();
        }
        // A dead slime taken out leaves smaller ones.
        since().forEach(Entity::discard);
        return xp == 0 ? items.toString() : items + " xp " + xp;
    }

    /** The entities which came since the mark, in the order of their numbers. */
    private List<Entity> since() {
        List<Entity> all = new ArrayList<>();
        for (Entity e : client.player.level().getAllEntities()) if (e.getId() > mark && !(e instanceof ServerPlayer)) all.add(e);
        all.sort(Comparator.comparingInt(Entity::getId));
        return all;
    }

    /** What the menu holds besides the player's own slots, its numbers, the stack held by the cursor, the one in
     * the main hand and the level. */
    private String shown(ServerPlayer player, AbstractContainerMenu menu) throws IllegalAccessException {
        StringJoiner s = new StringJoiner(" ");
        for (int i = 0; i < menu.slots.size(); i++) {
            Slot slot = menu.slots.get(i);
            if (!(slot.container instanceof Inventory) && slot.hasItem()) s.add(i + "=" + text(slot.getItem()));
        }
        for (Object data : (List<?>) DATA.get(menu)) s.add(Integer.toString(((DataSlot) data).get()));
        if (!menu.getCarried().isEmpty()) s.add("carried " + text(menu.getCarried()));
        if (!player.getMainHandItem().isEmpty()) s.add("hand " + text(player.getMainHandItem()));
        return s + " level " + player.experienceLevel;
    }

    private static final Set<String> PLACE = Set.of("id", "x", "y", "z");

    private String contents(BlockPos p) {
        BlockEntity held = client.player.level().getBlockEntity(p);
        if (held == null) return "nothing";
        CompoundTag saved = held.saveWithFullMetadata(server.registryAccess());
        PLACE.forEach(saved::remove);
        // Written even when it holds nothing.
        if (saved.getCompoundOrEmpty("components").isEmpty()) saved.remove("components");
        return text(saved);
    }

    private void line(String field, String name, int first, int last, String value) {
        out.printf("%d t %s %s %d %d %s\n", tick.getAsInt(), field, name, first, last, value);
    }

    // ---- texts, the same on both sides whatever the order in which things are kept ----

    private String text(ItemStack stack) {
        CompoundTag saved = (CompoundTag) ItemStack.CODEC.encodeStart(written, stack).getOrThrow();
        String s = saved.getStringOr("id", "?") + "*" + saved.getIntOr("count", 1);
        return saved.contains("components") ? s + text(saved.get("components")) : s;
    }

    static String text(Tag tag) {
        return switch (tag) {
            case CompoundTag c -> {
                StringJoiner s = new StringJoiner(",", "{", "}");
                for (String key : new TreeSet<>(c.keySet())) s.add(key + ":" + text(c.get(key)));
                yield s.toString();
            }
            case ListTag l -> {
                StringJoiner s = new StringJoiner(",", "[", "]");
                for (Tag t : l) s.add(text(t));
                yield s.toString();
            }
            case ByteArrayTag a -> "B" + Arrays.toString(a.getAsByteArray()).replace(" ", "");
            case IntArrayTag a -> "I" + Arrays.toString(a.getAsIntArray()).replace(" ", "");
            case LongArrayTag a -> "L" + Arrays.toString(a.getAsLongArray()).replace(" ", "");
            case StringTag s -> quoted(s.value());
            case ByteTag n -> n.value() + "b";
            case ShortTag n -> n.value() + "s";
            case IntTag n -> Integer.toString(n.value());
            case LongTag n -> n.value() + "L";
            case FloatTag n -> n.value() == (int) n.value() ? (int) n.value() + "f" : String.format("%08xf", Float.floatToRawIntBits(n.value()));
            case DoubleTag n -> n.value() == (int) n.value() ? (int) n.value() + "d" : String.format("%016xd", Double.doubleToRawLongBits(n.value()));
            case EndTag n -> "end";
        };
    }

    private static String quoted(String text) {
        StringBuilder s = new StringBuilder("\"");
        for (char c : text.toCharArray()) {
            if (c == '"' || c == '\\') s.append('\\');
            if (c < ' ') s.append(String.format("\\u%04x", (int) c));
            else s.append(c);
        }
        return s.append('"').toString();
    }
}

// Extractor of the integrated server's command tree (docs/specs/commands.md § 1), run during
// preparation with the installed game's client jar. The tree is built like the server of a
// singleplayer game ("integrated" selection), then filtered for each of the five permission
// levels (0 everyone … 4 owners) as when it is sent to the player, and encoded in the exact
// format of the `commands` packet (node order, flags, suggestion ids included).
// Output: 5 × (big-endian u32 length, packet body without id), levels 0 to 4.
// Usage: java -cp <client jar;libraries> CommandsExtractor.java <output.bin>
import java.io.ByteArrayOutputStream;
import java.io.DataOutputStream;
import java.lang.reflect.Field;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Map;
import com.mojang.brigadier.CommandDispatcher;
import com.mojang.brigadier.builder.ArgumentBuilder;
import com.mojang.brigadier.tree.CommandNode;
import com.mojang.brigadier.tree.RootCommandNode;
import io.netty.buffer.Unpooled;
import net.minecraft.SharedConstants;
import net.minecraft.commands.CommandBox;
import net.minecraft.commands.CommandSourceStack;
import net.minecraft.commands.Commands;
import net.minecraft.commands.SuggestionBox;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.protocol.game.ClientboundCommandsPacket;
import net.minecraft.server.Bootstrap;
import net.minecraft.server.permissions.LevelBasedPermissionSet;
import net.minecraft.server.permissions.PermissionLevel;
import net.minecraft.server.permissions.PermissionProviderCheck;
import net.minecraft.server.permissions.PermissionSet;

public class CommandsExtractor {
    // Whether a node may be used with these permissions.
    static boolean usableBy(CommandNode<?> node, PermissionSet permissions) {
        return node instanceof RootCommandNode || ((PermissionProviderCheck<?>) node.getRequirement()).test(() -> permissions);
    }

    // Copies the nodes usable by `who` under `to` (redirects followed through `done`).
    static <S> void usable(CommandNode<S> from, CommandNode<S> to, PermissionSet who, Map<CommandNode<S>, CommandNode<S>> done) {
        for (CommandNode<S> child : from.getChildren()) {
            if (!usableBy(child, who)) continue;
            ArgumentBuilder<S, ?> b = child.createBuilder();
            if (b.getRedirect() != null) b.redirect(done.get(b.getRedirect()));
            CommandNode<S> copy = b.build();
            done.put(child, copy);
            to.addChild(copy);
            if (!child.getChildren().isEmpty()) usable(child, copy, who, done);
        }
    }

    // The tree of `S`, sent to a player who has the permissions of `level`.
    static <S> byte[] sent(CommandNode<S> all, int level) {
        RootCommandNode<S> root = new RootCommandNode<>();
        Map<CommandNode<S>, CommandNode<S>> done = new HashMap<>();
        done.put(all, root);
        usable(all, root, LevelBasedPermissionSet.forLevel(PermissionLevel.byId(level)), done);
        var inspector = new ClientboundCommandsPacket.NodeInspector<S>() {
            @Override
            public boolean isExecutable(CommandNode<? extends S> node) {
                return node.getCommand() != null;
            }

            @Override
            public boolean isRestricted(CommandNode<? extends S> node) {
                return !usableBy(node, PermissionSet.NO_PERMISSIONS);
            }
        };
        FriendlyByteBuf buf = new FriendlyByteBuf(Unpooled.buffer());
        ClientboundCommandsPacket.STREAM_CODEC.encode(buf, new ClientboundCommandsPacket(root, inspector));
        byte[] body = new byte[buf.readableBytes()];
        buf.readBytes(body);
        return body;
    }

    public static void main(String[] args) throws Exception {
        if (args.length != 1) {
            System.err.println("usage: CommandsExtractor <output.bin>");
            System.exit(2);
        }
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        CommandDispatcher<CommandSourceStack> commands = new CommandDispatcher<>();
        Commands.registerVanillaCommands(commands, Commands.CommandSelection.INTEGRATED, Commands.createValidationContext());
        // What the players are sent is a second tree, made from that of the commands: only the game can build
        // it, and it hands it over to none but a connected player.
        Field tree = CommandBox.class.getDeclaredField("dispatcher");
        tree.setAccessible(true);
        CommandNode<?> all = ((CommandDispatcher<?>) tree.get(SuggestionBox.fromFullTree(commands))).getRoot();
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        DataOutputStream data = new DataOutputStream(out);
        for (int level = 0; level <= 4; level++) {
            byte[] body = sent(all, level);
            data.writeInt(body.length);
            data.write(body);
        }
        data.flush();
        Files.write(Path.of(args[0]), out.toByteArray());
    }
}

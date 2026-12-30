// Reference answers for the two-dimensional atlases (`rc-pack-shaders/src/stitch.rs`): lets the game read, place and
// reduce the images of its atlases, and writes one line per atlas and setting. Development tool, no window or GPU.
// Usage (through oracle.py):
//   java -cp <client jar;libraries> AtlasOracle.java table <out.txt> <client jar> [pack folder, lowest first...]
//       atlas, mip levels asked, anisotropy exponent, then: width, height, levels kept, number of sprites and the
//       fingerprints of the places, of the uniform blocks and of the pixels; or `failed` and the message
//   ... AtlasOracle.java list <out.txt> <client jar> <atlas> <levels> <anisotropy> [pack folder...]
//       name, x, y, width, height, frames of the animation, fingerprint of the pixels of each sprite
//   ... AtlasOracle.java random <out.txt> <cases>
//       placement alone, of sizes drawn by a generator that the Rust test has too: fingerprint of all the answers
import java.lang.reflect.*;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.util.*;
import com.mojang.blaze3d.platform.NativeImage;
import net.minecraft.SharedConstants;
import net.minecraft.client.*;
import net.minecraft.client.renderer.texture.*;
import net.minecraft.client.resources.metadata.gui.GuiMetadataSection;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.server.Bootstrap;
import net.minecraft.server.packs.*;
import net.minecraft.server.packs.repository.PackSource;
import net.minecraft.server.packs.resources.MultiPackResourceManager;

public class AtlasOracle {
    static final String[] ATLASES = {"banner_patterns", "blocks", "celestials", "chests", "decorated_pot", "gui", "items",
            "map_decorations", "paintings", "particles", "shield_patterns", "shulker_boxes"};
    static final int BLOCK = 144;
    static final sun.misc.Unsafe UNSAFE = unsafe();
    static Options options;

    static sun.misc.Unsafe unsafe() {
        try {
            Field f = sun.misc.Unsafe.class.getDeclaredField("theUnsafe");
            f.setAccessible(true);
            return (sun.misc.Unsafe) f.get(null);
        } catch (ReflectiveOperationException e) {
            throw new RuntimeException(e);
        }
    }

    /** FNV-1a, 64 bits. */
    static final class Print {
        long h = 0xcbf29ce484222325L;

        void add(int b) {
            h = (h ^ (b & 0xff)) * 0x100000001b3L;
        }

        void add(String s) {
            for (byte b : s.getBytes(StandardCharsets.UTF_8)) add(b);
        }

        public String toString() {
            return String.format("%016x", h);
        }
    }

    @SuppressWarnings("removal")
    static void put(Object target, String field, Object value) throws Exception {
        UNSAFE.putObject(target, UNSAFE.objectFieldOffset(target.getClass().getDeclaredField(field)), value);
    }

    /** The placement reads two options of the running game: nothing else of it exists here. */
    static void game() throws Exception {
        Minecraft game = (Minecraft) UNSAFE.allocateInstance(Minecraft.class);
        options = (Options) UNSAFE.allocateInstance(Options.class);
        put(game, "options", options);
        Field instance = Minecraft.class.getDeclaredField("instance");
        instance.setAccessible(true);
        instance.set(null, game);
    }

    static <T> void option(String field, T value) throws Exception {
        Object option = UNSAFE.allocateInstance(OptionInstance.class);
        put(option, "value", value);
        put(options, field, option);
    }

    static MultiPackResourceManager packs(String jar, List<String> folders) {
        List<PackResources> packs = new ArrayList<>();
        packs.add((PackResources) new FilePackResources.FileResourcesSupplier(Path.of(jar)).openMetadata(location("jar")));
        for (String folder : folders) packs.add(new PathPackResources(location(folder), Path.of(folder)));
        return new MultiPackResourceManager(PackType.CLIENT_RESOURCES, packs);
    }

    static PackLocationInfo location(String id) {
        return new PackLocationInfo(id, Component.literal(id), PackSource.DEFAULT, Optional.empty());
    }

    static SpriteLoader.Preparations load(MultiPackResourceManager packs, String atlas, int levels, int anisotropy)
            throws Exception {
        option("textureFiltering", anisotropy == 0 ? TextureFilteringMethod.NONE : TextureFilteringMethod.ANISOTROPIC);
        option("maxAnisotropyBit", anisotropy);
        Identifier id = Identifier.withDefaultNamespace(atlas);
        SpriteLoader loader = new SpriteLoader(id, 16384);
        SpriteLoader.Preparations made = loader.loadAndStitch(packs, id, levels, Runnable::run,
                atlas.equals("gui") ? Set.of(GuiMetadataSection.TYPE) : Set.of()).join();
        made.readyForUpload().join();
        return made;
    }

    static NativeImage[] levels(TextureAtlasSprite sprite) throws Exception {
        Field f = SpriteContents.class.getDeclaredField("byMipLevel");
        f.setAccessible(true);
        return (NativeImage[]) f.get(sprite.contents());
    }

    static void pixels(TextureAtlasSprite sprite, Print print) throws Exception {
        for (NativeImage level : levels(sprite)) {
            print.add(level.getWidth() + "x" + level.getHeight() + "\n");
            for (int argb : level.getPixels()) {
                print.add(argb >> 16);
                print.add(argb >> 8);
                print.add(argb);
                print.add(argb >>> 24);
            }
        }
    }

    static String place(Identifier name, TextureAtlasSprite s) {
        return name + "\t" + s.getX() + "\t" + s.getY() + "\t" + s.contents().width() + "\t" + s.contents().height();
    }

    static List<Map.Entry<Identifier, TextureAtlasSprite>> sorted(SpriteLoader.Preparations made) {
        return made.regions().entrySet().stream().sorted(Comparator.comparing(e -> e.getKey().toString())).toList();
    }

    static Throwable cause(Throwable e) {
        return e.getCause() == null ? e : cause(e.getCause());
    }

    static String table(MultiPackResourceManager packs, String atlas, int levels, int anisotropy) throws Exception {
        String asked = atlas + "\t" + levels + "\t" + anisotropy + "\t";
        SpriteLoader.Preparations made;
        try {
            made = load(packs, atlas, levels, anisotropy);
        } catch (java.util.concurrent.CompletionException e) {
            return asked + "failed\t" + cause(e).getMessage() + "\n";
        }
        Print places = new Print(), blocks = new Print(), pixels = new Print();
        int mips = made.mipLevel();
        ByteBuffer block = ByteBuffer.allocateDirect(BLOCK * (mips + 1)).order(ByteOrder.nativeOrder());
        for (Map.Entry<Identifier, TextureAtlasSprite> e : sorted(made)) {
            places.add(place(e.getKey(), e.getValue()) + "\n");
            for (int i = 0; i < block.capacity(); i++) block.put(i, (byte) 0);
            e.getValue().uploadSpriteUbo(block, 0, mips, made.width(), made.height(), BLOCK);
            for (int i = 0; i < block.capacity(); i++) blocks.add(block.get(i));
            pixels(e.getValue(), pixels);
        }
        return asked + made.width() + "\t" + made.height() + "\t" + mips + "\t" + made.regions().size() + "\t" + places
                + "\t" + blocks + "\t" + pixels + "\n";
    }

    static String list(MultiPackResourceManager packs, String atlas, int levels, int anisotropy) throws Exception {
        StringBuilder out = new StringBuilder();
        for (Map.Entry<Identifier, TextureAtlasSprite> e : sorted(load(packs, atlas, levels, anisotropy))) {
            Print pixels = new Print();
            pixels(e.getValue(), pixels);
            String frames = e.getValue().isAnimated() ? e.getValue().contents().getUniqueFrames().toString() : "-";
            out.append(place(e.getKey(), e.getValue())).append('\t').append(frames).append('\t').append(pixels).append('\n');
        }
        return out.toString();
    }

    record Box(Identifier name, int width, int height) implements Stitcher.Entry {
    }

    static int seed;

    static int draw(int bound) {
        seed = seed * 1664525 + 1013904223;
        return (seed >>> 16) % bound;
    }

    /** The refused piece, in a line of ours: the exception only names it in its message, compared with that of each. */
    static String refused(List<Box> boxes, StitcherException e) {
        Box box = boxes.stream().filter(b -> new StitcherException(b, List.of()).getMessage().equals(e.getMessage()))
                .findFirst().orElseThrow();
        return "no room\t" + box.name() + "\t" + box.width() + "\t" + box.height() + "\n";
    }

    static String random(int cases) {
        Print all = new Print();
        int failed = 0;
        for (int c = 0; c < cases; c++) {
            seed = c;
            int side = 64 << draw(5), levels = draw(5), anisotropy = draw(6), count = 1 + draw(60);
            Stitcher<Box> stitcher = new Stitcher<>(side, side, levels, anisotropy);
            List<Box> boxes = new ArrayList<>();
            for (int i = 0; i < count; i++) {
                int width = draw(3) == 0 ? 1 + draw(70) : 1 << draw(7), height = draw(3) == 0 ? 1 + draw(70) : 1 << draw(7);
                String name = "n" + draw(4) + ":" + (char) ('a' + draw(26)) + "/" + i;
                boxes.add(new Box(Identifier.parse(name), width, height));
            }
            boxes.forEach(stitcher::registerSprite);
            try {
                stitcher.stitch();
            } catch (StitcherException e) {
                all.add(refused(boxes, e));
                failed++;
                continue;
            }
            all.add(stitcher.getWidth() + "x" + stitcher.getHeight() + "\n");
            stitcher.gatherSprites((box, x, y, padding) -> all.add(box.name() + "\t" + x + "\t" + y + "\t" + padding + "\n"));
        }
        return cases + " cases, " + failed + " failed, " + all + "\n";
    }

    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        net.minecraft.client.core.registries.BuiltInClientRegistries.bootStrap();
        List<String> rest = List.of(args).subList(2, args.length);
        StringBuilder out = new StringBuilder();
        switch (args[0]) {
            case "random" -> out.append(random(Integer.parseInt(rest.get(0))));
            case "list" -> {
                game();
                MultiPackResourceManager packs = packs(rest.get(0), rest.subList(4, rest.size()));
                out.append(list(packs, rest.get(1), Integer.parseInt(rest.get(2)), Integer.parseInt(rest.get(3))));
            }
            case "table" -> {
                game();
                MultiPackResourceManager packs = packs(rest.get(0), rest.subList(1, rest.size()));
                for (String atlas : ATLASES) {
                    // Only the blocks have mip levels.
                    int most = atlas.equals("blocks") ? 4 : 0;
                    for (int levels = 0; levels <= most; levels++) out.append(table(packs, atlas, levels, 0));
                    for (int anisotropy = 1; anisotropy <= 3; anisotropy++) out.append(table(packs, atlas, most, anisotropy));
                }
            }
            default -> throw new IllegalArgumentException(args[0]);
        }
        Files.writeString(Path.of(args[1]), out);
        System.exit(0);
    }
}

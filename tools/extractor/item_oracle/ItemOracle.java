// Reference reader of item data for the tests of our own reader (development tool, never run by
// the game): calls the installed official game on the texts of a list, the way the Java extractors
// call the game's API, so that our answers can be compared with the game's on the same input.
// Run it through `oracle.py`, which builds the classpath of the installed game.
//
// Input: one request per line, `<kind> <name> <text>` separated by tabs. Kinds:
//   component  <component id>  <SNBT>   value of an item component
//   predicate  <predicate id>  <SNBT>   value of a partial component predicate
//   text       -               <SNBT>   text component
//   stack      -               <SNBT>   stack as read from a save (what can be kept is kept)
//   item       -               <text>   item argument of a command
//   match      -               <text>   item predicate argument of a command
//   file       <folder>        <JSON>   file of a data pack, in a folder read again on a reload
// Output: the request, then `ok` with the canonical SNBT, the network bytes (hexadecimal) and the
// fingerprint, or `error` with the message and the canonical SNBT of what could be read.

import com.google.common.hash.HashCode;
import com.google.gson.JsonElement;
import com.mojang.brigadier.StringReader;
import com.mojang.brigadier.exceptions.CommandSyntaxException;
import com.mojang.serialization.Codec;
import com.mojang.serialization.DataResult;
import com.mojang.serialization.JsonOps;
import io.netty.buffer.Unpooled;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HexFormat;
import java.util.List;
import java.util.Optional;
import java.util.concurrent.ForkJoinPool;
import java.util.stream.Stream;
import net.minecraft.SharedConstants;
import net.minecraft.commands.ParseContext;
import net.minecraft.commands.arguments.item.ItemInput;
import net.minecraft.commands.arguments.item.ItemParser;
import net.minecraft.commands.arguments.item.ItemPredicateArgument;
import net.minecraft.core.HolderLookup;
import net.minecraft.core.LayeredRegistryAccess;
import net.minecraft.core.Registry;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.component.DataComponentPatch;
import net.minecraft.core.component.DataComponentType;
import net.minecraft.core.component.predicates.DataComponentPredicate;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.nbt.NbtOps;
import net.minecraft.nbt.SnbtPrinterTagVisitor;
import net.minecraft.nbt.Tag;
import net.minecraft.nbt.TagParser;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.chat.ComponentSerialization;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.RegistryDataLoader;
import net.minecraft.resources.RegistryOps;
import net.minecraft.server.Bootstrap;
import net.minecraft.server.RegistryLayer;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.repository.ServerPacksSource;
import net.minecraft.server.packs.resources.CloseableResourceManager;
import net.minecraft.server.packs.resources.MultiPackResourceManager;
import net.minecraft.tags.TagLoader;
import net.minecraft.util.HashOps;
import net.minecraft.util.StrictJsonParser;
import net.minecraft.world.item.ItemStack;

public class ItemOracle {
    static RegistryAccess access;
    static RegistryOps<Tag> ops;
    static RegistryOps<HashCode> hashes;
    /** For the files of a data pack: these registries and the ones read again on a reload. */
    static RegistryOps<JsonElement> files;

    /** Registries and tags of the base data pack, as a world without other packs has them. */
    static void load() {
        CloseableResourceManager resources =
                new MultiPackResourceManager(PackType.SERVER_DATA, List.of(ServerPacksSource.createVanillaPackSource().fullResources()));
        LayeredRegistryAccess<RegistryLayer> layers = RegistryLayer.createRegistryAccess();
        List<Registry.PendingTags<?>> tags =
                TagLoader.loadTagsForExistingRegistries(resources, layers.getLayer(RegistryLayer.STATIC));
        List<HolderLookup.RegistryLookup<?>> known =
                TagLoader.buildUpdatedLookups(layers.getAccessForLoading(RegistryLayer.WORLD), tags);
        RegistryAccess.Frozen world =
                RegistryDataLoader.load(resources, known, RegistryDataLoader.WORLD_REGISTRIES, ForkJoinPool.commonPool()).join();
        RegistryAccess.Frozen dimensions = RegistryDataLoader.load(resources,
                Stream.concat(known.stream(), world.listRegistries()).toList(),
                RegistryDataLoader.DIMENSION_REGISTRIES, ForkJoinPool.commonPool()).join();
        access = layers.replaceFrom(RegistryLayer.WORLD, world, dimensions).compositeAccess();
        tags.forEach(Registry.PendingTags::apply);
        BuiltInRegistries.DATA_COMPONENT_INITIALIZERS.build(access).forEach(p -> p.apply());
        ops = access.createSerializationContext(NbtOps.INSTANCE);
        hashes = access.createSerializationContext(HashOps.CRC32C_INSTANCE);
        List<HolderLookup.RegistryLookup<?>> frozen = access.listRegistries().toList();
        RegistryAccess.Frozen reloaded =
                RegistryDataLoader.load(resources, frozen, RegistryDataLoader.RELOADABLE_REGISTRIES, ForkJoinPool.commonPool()).join();
        files = HolderLookup.Provider.create(Stream.concat(frozen.stream(), reloaded.listRegistries()))
                .createSerializationContext(JsonOps.INSTANCE);
    }

    static String text(Tag t) {
        return t.toString().replace("\t", "\\t").replace("\n", "\\n");
    }

    static String line(String s) {
        return s.replace("\t", "\\t").replace("\n", "\\n");
    }

    static <T> String answer(Codec<T> codec, StreamCodec<? super RegistryFriendlyByteBuf, T> network, DataResult<T> read) {
        if (read.isError()) {
            Optional<String> kept = read.resultOrPartial().flatMap(v -> codec.encodeStart(ops, v).result()).map(ItemOracle::text);
            return "error\t" + line(read.error().orElseThrow().message()) + "\t" + kept.orElse("-");
        }
        T value = read.getOrThrow();
        String canonical = text(codec.encodeStart(ops, value).getOrThrow());
        String bytes = "-";
        if (network != null) {
            RegistryFriendlyByteBuf buf = new RegistryFriendlyByteBuf(Unpooled.buffer(), access);
            network.encode(buf, value);
            byte[] b = new byte[buf.readableBytes()];
            buf.readBytes(b);
            bytes = HexFormat.of().formatHex(b);
        }
        DataResult<HashCode> hash = codec.encodeStart(hashes, value);
        return "ok\t" + canonical + "\t" + bytes + "\t" + hash.result().map(h -> Integer.toString(h.asInt())).orElse("-");
    }

    static <T> String component(DataComponentType<T> type, Tag value) {
        Codec<T> codec = type.codecOrThrow();
        return answer(codec, type.streamCodec(), codec.parse(ops, value));
    }

    static <T extends DataComponentPredicate> String predicate(DataComponentPredicate.Type<T> type, Tag value) {
        return answer(type.codec(), null, type.codec().parse(ops, value));
    }

    static String file(String folder, String json) {
        Codec<?> codec = RegistryDataLoader.RELOADABLE_REGISTRIES.stream()
                .filter(r -> r.key().identifier().getPath().equals(folder)).findFirst().orElseThrow().elementCodec();
        DataResult<?> read = codec.parse(files, StrictJsonParser.parse(json));
        return read.isError() ? "error\t" + line(read.error().orElseThrow().message()) : "ok";
    }

    static String ask(String kind, String name, String text) {
        try {
            switch (kind) {
                case "file" -> {
                    return file(name, text);
                }
                case "item" -> {
                    StringReader r = new StringReader(text);
                    ItemInput in = new ItemParser(access).parse(r);
                    return "ok\t" + line(in.createItemStack(1).getComponentsPatch().toString()) + "\t" + r.getCursor();
                }
                case "match" -> {
                    StringReader r = new StringReader(text);
                    ItemPredicateArgument.INSTANCE.parse(r, new ParseContext.Simple(net.minecraft.server.permissions.PermissionSet.ALL_PERMISSIONS,
                            access, net.minecraft.world.flag.FeatureFlags.REGISTRY.allFlags(), net.minecraft.commands.arguments.ValidationWrapper.Provider.IMMEDIATE));
                    return "ok\t" + r.getCursor();
                }
                default -> {
                }
            }
            Tag value = TagParser.create(NbtOps.INSTANCE).parseFully(text);
            return switch (kind) {
                case "component" -> component(BuiltInRegistries.DATA_COMPONENT_TYPE.getValue(Identifier.parse(name)), value);
                case "predicate" -> predicate(BuiltInRegistries.DATA_COMPONENT_PREDICATE_TYPE.getValue(Identifier.parse(name)), value);
                case "text" -> answer(ComponentSerialization.CODEC, ComponentSerialization.STREAM_CODEC, ComponentSerialization.CODEC.parse(ops, value));
                case "stack" -> answer(ItemStack.CODEC, ItemStack.STREAM_CODEC, ItemStack.CODEC.parse(ops, value));
                default -> throw new IllegalArgumentException("unknown request kind " + kind);
            };
        } catch (CommandSyntaxException e) {
            return "refused\t" + line(e.getMessage()) + "\t" + e.getCursor();
        } catch (RuntimeException e) {
            return "exception\t" + line(e.toString());
        }
    }

    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        load();
        List<String> out = new ArrayList<>();
        for (String l : Files.readAllLines(Path.of(args[0]), StandardCharsets.UTF_8)) {
            if (l.isBlank() || l.startsWith("//")) {
                continue;
            }
            String[] f = l.split("\t", 3);
            out.add(l + "\t" + ask(f[0], f[1], f[2]));
        }
        Files.write(Path.of(args[1]), out, StandardCharsets.UTF_8);
        System.err.println(out.size() + " answers -> " + args[1]);
        System.exit(0);
    }
}

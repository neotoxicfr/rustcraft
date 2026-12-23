// Reference converter for the rc-datafix tests (development tool, never run by the game).
//
// Calls the official game's own data conversion on NBT files, the way the Java extractors call
// the game's API, so that our conversion can be compared with the game's on the same input.
// Run it through `oracle.py`, which builds the classpath of the installed game.
//
//   convert <type> <versions> <in.nbt> <out.nbt>   one uncompressed named-root NBT file
//   batch <list.txt>                               one line per file: type, versions, in, out and,
//                                                  for a chunk, dimension and generator,
//                                                  separated by tabs (paths may have spaces)
//   dump <version[.sub]> <out.txt>                 every data type's shape at that version
//   rules <out.txt>                                every rule in order, and the data types it reaches
//   cases <list.txt> <results.txt>                 used by `oracle.py cases`: one line per case
//                                                  (type, versions, in, out); a failure is a result
//   upgrade <world>...                             moves the files of these world folders, in place, the
//                                                  way the game does before it opens an old world
//
// <type> is the lowercase name of one of the game's data file types (chunk, player, level,
// entity_chunk, poi_chunk, structure, hotbar, ...) or of a kind found inside files (item_stack,
// entity, block_entity, ...). <versions> is `from`, or `from..to` to stop at a chosen version.

import com.google.gson.JsonElement;
import com.mojang.datafixers.DSL;
import com.mojang.datafixers.DataFix;
import com.mojang.datafixers.DataFixUtils;
import com.mojang.datafixers.DataFixer;
import com.mojang.datafixers.schemas.Schema;
import com.mojang.datafixers.types.Type;
import com.mojang.serialization.Dynamic;
import com.mojang.serialization.JsonOps;
import java.io.BufferedWriter;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import net.minecraft.SharedConstants;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.ListTag;
import net.minecraft.nbt.NbtAccounter;
import net.minecraft.nbt.NbtIo;
import net.minecraft.nbt.NbtOps;
import net.minecraft.nbt.Tag;
import net.minecraft.server.Bootstrap;
import net.minecraft.util.StrictJsonParser;
import net.minecraft.util.datafix.DataFixTypes;
import net.minecraft.util.datafix.DataFixers;
import net.minecraft.util.datafix.fixes.References;
import net.minecraft.util.worldupdate.UpgradeProgress;
import net.minecraft.world.level.storage.LevelStorageSource;
import org.apache.logging.log4j.Level;
import org.apache.logging.log4j.LogManager;
import org.apache.logging.log4j.core.LogEvent;
import org.apache.logging.log4j.core.Logger;
import org.apache.logging.log4j.core.appender.AbstractAppender;
import org.apache.logging.log4j.core.config.Property;

public class DatafixOracle {
    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        DataFixer fixer = DataFixers.getDataFixer();
        switch (args[0]) {
            case "convert" -> convert(fixer, args);
            case "batch" -> {
                List<String> lines = Files.readAllLines(Path.of(args[1]), StandardCharsets.UTF_8);
                for (int i = 0; i < lines.size(); i++) {
                    if (lines.get(i).isBlank()) {
                        continue;
                    }
                    String[] f = lines.get(i).split("\t"); // empty last fields are dropped
                    if (f.length < 4 || f.length > 6) {
                        throw new IllegalArgumentException(args[1] + ":" + (i + 1)
                                + ": expected 4 to 6 fields separated by tabs, found " + f.length);
                    }
                    String[] withMode = new String[f.length + 1];
                    withMode[0] = "convert";
                    System.arraycopy(f, 0, withMode, 1, f.length);
                    convert(fixer, withMode);
                }
            }
            case "dump" -> dump(fixer, args[1], Path.of(args[2]));
            case "rules" -> rules(fixer, Path.of(args[1]));
            case "cases" -> cases(fixer, Path.of(args[1]), Path.of(args[2]));
            case "upgrade" -> {
                Bootstrap.bootStrap();
                for (String world : List.of(args).subList(1, args.length)) {
                    upgrade(Path.of(world).toAbsolutePath());
                }
            }
            default -> throw new IllegalArgumentException("unknown mode " + args[0]);
        }
    }

    /** No server and no client: only the part of the opening that moves files. */
    private static void upgrade(Path world) throws Exception {
        LevelStorageSource saves = LevelStorageSource.createDefault(world.getParent());
        try (var access = saves.createAccess(world.getFileName().toString())) {
            DataFixers.getFileFixer().fix(access, access.getUnfixedDataTag(false), new UpgradeProgress());
        }
    }

    /** `versions` is "from" or "from..to". */
    private static <T> Dynamic<T> update(DataFixer fixer, String type, String versions, Dynamic<T> data)
            throws ReflectiveOperationException {
        String[] parts = versions.split("\\.\\.");
        int from = Integer.parseInt(parts[0]);
        int to = parts.length > 1
                ? Integer.parseInt(parts[1])
                : SharedConstants.getCurrentVersion().dataVersion().version();
        return kind(type) instanceof DataFixTypes file
                ? file.update(fixer, data, from, to)
                : fixer.update((DSL.TypeReference) kind(type), data, from, to);
    }

    /** A kind of file (`player`, `chunk`, `stats`...), else a nested kind (`item_stack`, `entity`...). */
    private static Object kind(String type) throws ReflectiveOperationException {
        String name = type.toUpperCase(Locale.ROOT);
        for (DataFixTypes file : DataFixTypes.values()) {
            if (file.name().equals(name)) {
                return file;
            }
        }
        return References.class.getField(name).get(null);
    }

    /** args: convert type versions in out [dimension [generator]] (a chunk's conversion context). */
    private static void convert(DataFixer fixer, String[] args) throws Exception {
        Path in = Path.of(args[3]);
        Path out = Path.of(args[4]);
        CompoundTag tag;
        try (DataInputStream s = new DataInputStream(Files.newInputStream(in))) {
            tag = NbtIo.read(s, NbtAccounter.unlimitedHeap());
        }
        // A chunk is converted with its dimension and generator, given to the rules and
        // removed afterwards, the way the game's chunk reader does it.
        boolean withContext = args.length > 5;
        if (withContext) {
            CompoundTag context = new CompoundTag();
            context.putString("dimension", args[5]);
            if (args.length > 6) {
                context.putString("generator", args[6]);
            }
            tag.put("__context", context);
        }
        CompoundTag fixed =
                (CompoundTag) update(fixer, args[1], args[2], new Dynamic<Tag>(NbtOps.INSTANCE, tag)).getValue();
        if (withContext) {
            fixed.remove("__context");
        }
        try (DataOutputStream s = new DataOutputStream(Files.newOutputStream(out))) {
            NbtIo.write(fixed, s);
        }
    }

    /**
     * Each line: type, versions, in, out. A `.json` file is converted as JSON, any other as one
     * unnamed NBT value. `results` gets one line per case: `ok`, `unread` (the game could not read
     * or write the outermost value entirely: it logs that, and goes on with what it has) or
     * `failure` (an error stopped the conversion: no output), then the reason.
     */
    private static void cases(DataFixer fixer, Path list, Path results) throws Exception {
        List<String> notes = new ArrayList<>();
        boolean[] unread = {false};
        AbstractAppender listener = new AbstractAppender("oracle", null, null, true, Property.EMPTY_ARRAY) {
            @Override
            public void append(LogEvent event) {
                boolean library = event.getLoggerName().startsWith("com.mojang.datafixers.");
                // Other loggers speak of the machine, when the game describes it in a crash report.
                if ((library || event.getLoggerName().startsWith("net.minecraft."))
                        && event.getLevel().isMoreSpecificThan(Level.WARN)) {
                    notes.add(event.getMessage().getFormattedMessage());
                    unread[0] |= library;
                }
            }
        };
        listener.start();
        ((Logger) LogManager.getRootLogger()).addAppender(listener);
        try (BufferedWriter w = Files.newBufferedWriter(results, StandardCharsets.UTF_8)) {
            for (String line : Files.readAllLines(list, StandardCharsets.UTF_8)) {
                String[] f = line.split("\t");
                notes.clear();
                unread[0] = false;
                kind(f[0]); // a wrong name is a mistake in the case, not a failure of the conversion
                String status;
                try {
                    convertCase(fixer, f[0], f[1], Path.of(f[2]), Path.of(f[3]), notes);
                    status = unread[0] ? "unread" : "ok";
                } catch (Exception | StackOverflowError e) {
                    status = "failure";
                    notes.add(reason(e));
                }
                w.write(status + "\t" + String.join(" | ", notes).replaceAll("\\s+", " "));
                w.newLine();
            }
        }
    }

    private static void convertCase(
            DataFixer fixer, String type, String versions, Path in, Path out, List<String> notes) throws Exception {
        if (in.toString().endsWith(".json")) {
            JsonElement json = StrictJsonParser.parse(Files.readString(in));
            Dynamic<JsonElement> fixed = update(fixer, type, versions, new Dynamic<>(JsonOps.INSTANCE, json));
            Files.writeString(out, fixed.getValue().toString());
            return;
        }
        Tag tag;
        try (DataInputStream s = new DataInputStream(Files.newInputStream(in))) {
            tag = NbtIo.readAnyTag(s, NbtAccounter.unlimitedHeap());
        }
        Tag fixed = update(fixer, type, versions, new Dynamic<>(NbtOps.INSTANCE, tag)).getValue();
        // The context of a chunk is removed like the game's chunk reader does it.
        if (type.equals("chunk") && fixed instanceof CompoundTag chunk) {
            chunk.remove("__context");
        }
        dropUntyped(fixed, notes);
        try (DataOutputStream s = new DataOutputStream(Files.newOutputStream(out))) {
            NbtIo.writeAnyTag(fixed, s);
        }
    }

    /**
     * A JSON null kept in a text can leave a field holding the end tag. The game carries it in memory;
     * written to a file it would close the compound there and lose the fields that follow.
     */
    private static void dropUntyped(Tag tag, List<String> notes) {
        if (tag instanceof CompoundTag compound) {
            for (String key : List.copyOf(compound.keySet())) {
                if (compound.get(key).getId() == Tag.TAG_END) {
                    compound.remove(key);
                    notes.add("field without a value left out: " + key);
                } else {
                    dropUntyped(compound.get(key), notes);
                }
            }
        } else if (tag instanceof ListTag list) {
            list.forEach(element -> dropUntyped(element, notes));
        }
    }

    /** The first cause of an error and the place in the game that raised it. */
    private static String reason(Throwable e) {
        while (e.getCause() != null) {
            e = e.getCause();
        }
        String place = "";
        for (StackTraceElement frame : e.getStackTrace()) {
            if (frame.getClassName().startsWith("net.minecraft.")) {
                place = " at " + frame;
                break;
            }
        }
        return e + place;
    }

    /** `version` is "N" or "N.sub" (a sub-version step of N). */
    private static void dump(DataFixer fixer, String version, Path out) throws Exception {
        String[] parts = version.split("\\.");
        int sub = parts.length > 1 ? Integer.parseInt(parts[1]) : 0;
        int key = DataFixUtils.makeKey(Integer.parseInt(parts[0]), sub);
        Schema schema = ((com.mojang.datafixers.DataFixerUpper) fixer).getSchema(key);
        // Not a PrintWriter: it hides write errors, and a cut report would pass for a full one.
        try (BufferedWriter w = Files.newBufferedWriter(out, StandardCharsets.UTF_8)) {
            for (var field : References.class.getFields()) {
                if (field.get(null) instanceof DSL.TypeReference ref) {
                    w.write("== " + ref.typeName());
                    w.newLine();
                    try {
                        w.write(String.valueOf(schema.getType(ref)));
                    } catch (RuntimeException e) {
                        w.write("(absent: " + e.getMessage() + ")");
                    }
                    w.newLine();
                }
            }
        }
    }

    /**
     * One line per rule, in the order they apply: step, class, and the data types (files and nested
     * kinds) in which it finds something to change. The game compares the shape a rule expects with
     * the one the data has at that moment, and silently skips the rule where they differ.
     */
    private static void rules(DataFixer fixer, Path out) throws Exception {
        var listField = com.mojang.datafixers.DataFixerUpper.class.getDeclaredField("globalList");
        listField.setAccessible(true);
        List<DataFix> fixes = new ArrayList<>();
        for (Object fix : (List<?>) listField.get(fixer)) {
            fixes.add((DataFix) fix);
        }
        Map<DSL.TypeReference, Type<?>> shapes = new LinkedHashMap<>();
        List<DSL.TypeReference> refs = new ArrayList<>();
        for (var field : References.class.getFields()) {
            if (field.get(null) instanceof DSL.TypeReference ref) {
                refs.add(ref);
            }
        }
        try (BufferedWriter w = Files.newBufferedWriter(out, StandardCharsets.UTF_8)) {
            int before = DataFixUtils.makeKey(99, 0);
            for (DataFix fix : fixes) {
                int key = fix.getVersionKey();
                if (key != before || shapes.isEmpty()) {
                    // A kind joins at the end of the first step that knows it.
                    addNewShapes(fixer, before, refs, shapes);
                    before = key;
                }
                List<String> reached = new ArrayList<>();
                for (var shape : shapes.entrySet()) {
                    var rewritten = fix.getRule().rewrite(shape.getValue());
                    if (rewritten.isEmpty()) {
                        reached.add("!" + shape.getKey().typeName());
                    } else if (!rewritten.get().view().isNop()) {
                        reached.add(shape.getKey().typeName());
                        shape.setValue(rewritten.get().view().newType());
                    }
                }
                int sub = DataFixUtils.getSubVersion(key);
                w.write(DataFixUtils.getVersion(key) + (sub == 0 ? "" : "." + sub) + "\t"
                        + fix.getClass().getSimpleName() + "\t" + String.join(" ", reached));
                w.newLine();
            }
            for (var shape : shapes.entrySet()) {
                Type<?> last = ((com.mojang.datafixers.DataFixerUpper) fixer).getSchema(before).getType(shape.getKey());
                if (!last.equals(shape.getValue(), true, false)) {
                    w.write("# shape at the end differs: " + shape.getKey().typeName());
                    w.newLine();
                }
            }
        }
    }

    private static void addNewShapes(
            DataFixer fixer, int key, List<DSL.TypeReference> refs, Map<DSL.TypeReference, Type<?>> shapes) {
        Schema schema = ((com.mojang.datafixers.DataFixerUpper) fixer).getSchema(key);
        for (DSL.TypeReference ref : refs) {
            if (!shapes.containsKey(ref)) {
                try {
                    shapes.put(ref, schema.getType(ref));
                } catch (RuntimeException e) {
                    // Not known yet at this step.
                }
            }
        }
    }
}

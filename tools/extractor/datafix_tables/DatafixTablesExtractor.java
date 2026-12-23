// Extractor of the three large tables read by the conversion rules of the oldest worlds
// (block numbers to block states, item damage values to items, item numbers to items), which are
// too long to be written in the repository. Neither registries nor game start are needed: the
// tables are plain data of the game's own data conversion.
//
// Output: an uncompressed NBT file, the same bytes at every run:
//   states             list of the new block states {Name, Properties?}, one per entry of the
//                      game's table: two entries may be equal and are still two
//   numbers            int array: for each state number (block * 16 + data, 0 to 4095) the index
//                      in `states`, numbers without an entry of their own already resolved
//   old_states         list of the block states as structure files wrote them before
//   old_state_numbers  int array: the state number of each of them
//   old_names          {<old block name>: <state number, int>}
//   items              {"<old item>.<damage>": <new item>}
//   item_numbers       {"<item number>": <old item>}
//
// Usage: java -cp <client jar;libraries> DatafixTablesExtractor.java <output.nbt>
import com.mojang.serialization.Dynamic;
import java.lang.reflect.Field;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.TreeSet;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.IntArrayTag;
import net.minecraft.nbt.ListTag;
import net.minecraft.nbt.NbtIo;
import net.minecraft.nbt.Tag;
import net.minecraft.util.datafix.fixes.BlockStateData;
import net.minecraft.util.datafix.fixes.EntityBlockStateFix;
import net.minecraft.util.datafix.fixes.ItemIdFix;
import net.minecraft.util.datafix.fixes.ItemStackTheFlatteningFix;

public class DatafixTablesExtractor {
    static Map<?, ?> table(Class<?> owner, String name) throws ReflectiveOperationException {
        Field f = owner.getDeclaredField(name);
        f.setAccessible(true);
        return (Map<?, ?>) f.get(null);
    }

    /** The state rebuilt field by field, always in the same order: the one the game builds may be
     *  written in another order from one run to the next. */
    static CompoundTag sorted(CompoundTag tag) {
        CompoundTag out = new CompoundTag();
        for (String key : new TreeSet<>(tag.keySet())) {
            Tag value = tag.get(key);
            out.put(key, value instanceof CompoundTag c ? sorted(c) : value);
        }
        return out;
    }

    static CompoundTag strings(Map<?, ?> table) {
        CompoundTag out = new CompoundTag();
        new TreeMap<>(table).forEach((key, value) -> out.putString(key.toString(), (String) value));
        return out;
    }

    public static void main(String[] args) throws Exception {
        CompoundTag root = new CompoundTag();

        // Every number gets an answer, a number without an entry of its own the very object of the
        // entry it falls back on: the conversion of chunks tells entries apart, not contents.
        Map<Object, Integer> entries = new IdentityHashMap<>();
        ListTag states = new ListTag();
        int[] numbers = new int[4096];
        for (int n = 0; n < numbers.length; n++) {
            Dynamic<?> state = BlockStateData.getTag(n);
            Integer entry = entries.putIfAbsent(state, states.size());
            if (entry == null) {
                entry = states.size();
                states.add(sorted((CompoundTag) state.getValue()));
            }
            numbers[n] = entry;
        }
        root.put("states", states);
        root.put("numbers", new IntArrayTag(numbers));

        record Old(CompoundTag state, int number) {}
        List<Old> old = new ArrayList<>();
        table(BlockStateData.class, "ID_BY_OLD").forEach((state, number) ->
            old.add(new Old(sorted((CompoundTag) ((Dynamic<?>) state).getValue()), (Integer) number)));
        old.sort(Comparator.comparingInt(Old::number).thenComparing(o -> o.state().toString()));
        ListTag oldStates = new ListTag();
        old.forEach(o -> oldStates.add(o.state()));
        root.put("old_states", oldStates);
        root.put("old_state_numbers", new IntArrayTag(old.stream().mapToInt(Old::number).toArray()));

        CompoundTag oldNames = new CompoundTag();
        for (var e : new TreeMap<>(table(BlockStateData.class, "ID_BY_OLD_NAME")).entrySet()) {
            String name = (String) e.getKey();
            int number = (Integer) e.getValue();
            // The entity rules read block numbers from a list of their own, not extracted because
            // it says the same.
            if (EntityBlockStateFix.getBlockId(name) != number >> 4) {
                throw new IllegalStateException("two block numbers for " + name);
            }
            oldNames.putInt(name, number);
        }
        root.put("old_names", oldNames);

        root.put("items", strings(table(ItemStackTheFlatteningFix.class, "MAP")));
        root.put("item_numbers", strings(table(ItemIdFix.class, "ITEM_NAMES")));
        NbtIo.write(root, Path.of(args[0]));
    }
}

// The terrain as the installed game computes it, for the bit-exact tests of rc-worldgen: draws, noises,
// densities, climates, biomes, then the blocks of a chunk before its decoration, without and with its caves.
// It only calls the game, as a mod would. Run by probe.py.
//
//     TerrainProbe FOLDER               draws, noises, densities, biomes
//     TerrainProbe FOLDER densities     synthetic.jsonl of the folder, a density a line
//     TerrainProbe FOLDER column        the density of whole columns
//     TerrainProbe FOLDER zoom          the biome cell taken for a block
//     TerrainProbe FOLDER terrain       whole chunks, without and with their caves

import java.io.*;
import java.nio.*;
import java.nio.file.*;
import java.lang.reflect.Method;
import java.util.*;

import net.minecraft.SharedConstants;
import net.minecraft.core.Holder;
import net.minecraft.core.HolderGetter;
import net.minecraft.core.HolderLookup;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.util.RandomSource;
import net.minecraft.world.level.biome.*;
import net.minecraft.world.level.levelgen.*;
import net.minecraft.world.level.levelgen.densityfunction.*;
import net.minecraft.world.level.levelgen.synth.*;
import com.mojang.datafixers.util.Pair;

public class TerrainProbe {
    static Path out;
    static final long[] SEEDS = {0L, -6214586474519478921L, 1234567890123456789L};
    static final int[][] POINTS = {
        {0, 0, 0}, {1, 2, 3}, {-17, 64, -33}, {123, -50, -456}, {1000, 100, -1000},
        {-2097153, 70, 2097155}, {30000000, -64, -29999999}, {7, 319, -9}, {-1, -1, -1}, {4, 8, 4},
        {-5, 12, 9}, {16, 40, -16}
    };

    static String h(float f) { return Integer.toHexString(Float.floatToRawIntBits(f)); }

    static PrintWriter pw(String name) throws IOException {
        return new PrintWriter(Files.newBufferedWriter(out.resolve(name)));
    }

    static void bin(String name, float[] v) throws IOException {
        ByteBuffer b = ByteBuffer.allocate(v.length * 4).order(ByteOrder.LITTLE_ENDIAN);
        for (float f : v) b.putFloat(f);
        Files.write(out.resolve(name), b.array());
    }

    /** Values of a volume in the order of the files: along y, then x, then z. */
    static float[] values(DensityBuffer b, DensityVolume v) {
        float[] f = new float[v.size()];
        int i = 0;
        for (int z = 0; z < v.sizeZ(); z++) for (int x = 0; x < v.sizeX(); x++) for (int y = 0; y < v.sizeY(); y++) f[i++] = b.get(v.indexUnchecked(x, y, z));
        return f;
    }

    static void append(StringBuilder sb, DensityBuffer b, DensityVolume v) {
        for (float f : values(b, v)) sb.append(' ').append(h(f));
    }

    static void rng() throws IOException {
        try (PrintWriter w = pw("rng.txt")) {
            for (long seed : SEEDS) {
                for (WorldgenRandom.Algorithm alg : new WorldgenRandom.Algorithm[]{WorldgenRandom.Algorithm.LEGACY, WorldgenRandom.Algorithm.XOROSHIRO}) {
                    String a = alg == WorldgenRandom.Algorithm.LEGACY ? "legacy" : "xoro";
                    RandomSource r = alg.newInstance(seed);
                    StringBuilder sb = new StringBuilder("seq " + a + " " + seed);
                    for (int i = 0; i < 4; i++) sb.append(' ').append(r.nextLong());
                    for (int i = 0; i < 4; i++) sb.append(' ').append(r.nextInt());
                    for (int n : new int[]{1, 2, 3, 7, 16, 100, 256, 1000000007}) sb.append(' ').append(r.nextInt(n));
                    for (int i = 0; i < 3; i++) sb.append(' ').append(Double.doubleToRawLongBits(r.nextDouble()));
                    for (int i = 0; i < 3; i++) sb.append(' ').append(Float.floatToRawIntBits(r.nextFloat()));
                    sb.append(' ').append(r.nextBoolean() ? 1 : 0);
                    r.consumeCount(5);
                    sb.append(' ').append(r.nextLong());
                    w.println(sb);
                    PositionalRandomFactory root = alg.newInstance(seed).forkPositional();
                    for (String name : new String[]{"minecraft:offset", "minecraft:terrain", "octave_-3", "minecraft:aquifer"}) {
                        RandomSource q = root.fromHashOf(name);
                        w.println("hash " + a + " " + seed + " " + name + " " + q.nextLong() + " " + q.nextLong());
                    }
                    for (int[] p : POINTS) {
                        RandomSource q = root.at(p[0], p[1], p[2]);
                        w.println("at " + a + " " + seed + " " + p[0] + " " + p[1] + " " + p[2] + " " + q.nextLong() + " " + q.nextLong());
                    }
                }
                w.println("zoom " + seed + " " + BiomeManager.obfuscateSeed(seed));
            }
        }
    }

    static HolderLookup.Provider lookup;

    static RandomState state(ResourceKey<NoiseGeneratorSettings> key, long seed) {
        NoiseGeneratorSettings s = lookup.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(key).value();
        return RandomState.createForTesting(lookup.lookupOrThrow(Registries.NOISE), seed, s);
    }

    static String presetName(ResourceKey<NoiseGeneratorSettings> k) { return k.identifier().getPath(); }

    static void noises(long seed) throws IOException {
        RandomState rs = state(NoiseGeneratorSettings.OVERWORLD, seed);
        try (PrintWriter w = pw("noises_" + seed + ".txt")) {
            lookup.lookupOrThrow(Registries.NOISE).listElements().sorted(Comparator.comparing(e -> e.key().identifier().toString())).forEach(e -> {
                Noise n = rs.getOrCreateNoise(e.key());
                StringBuilder sb = new StringBuilder(e.key().identifier().toString());
                sb.append(" range ").append(h(n.range().min())).append(' ').append(h(n.range().max()));
                sb.append(" pts");
                for (int[] p : POINTS) {
                    for (double s : new double[]{1.0, 0.25, 0.6666666666666666}) {
                        sb.append(' ').append(h(n.get(p[0] * s, p[1] * s, p[2] * s)));
                    }
                    sb.append(' ').append(h(n.get(p[0] + 0.37, p[1] * 0.5, p[2] * 1.3)));
                }
                DensityVolume v = new DensityVolume(3, 5, 3, -7, 20, 11, 1, 2, 3);
                DensityBuffer b = DensityBuffer.createUnpooled(v.size());
                b.fill(0.0F);
                n.addToVolume(b, v, 0.6666666666666666, 1.0, 1.0F);
                sb.append(" vol");
                append(sb, b, v);
                w.println(sb);
            });
        }
    }

    static ResourceKey<NoiseGeneratorSettings> presetFor(String path) {
        if (path.startsWith("overworld_amplified/")) return NoiseGeneratorSettings.AMPLIFIED;
        if (path.startsWith("overworld_large_biomes/")) return NoiseGeneratorSettings.LARGE_BIOMES;
        if (path.startsWith("nether/")) return NoiseGeneratorSettings.NETHER;
        if (path.startsWith("end/")) return NoiseGeneratorSettings.END;
        return NoiseGeneratorSettings.OVERWORLD;
    }

    static void densities(long seed) throws IOException {
        Map<ResourceKey<NoiseGeneratorSettings>, RandomState> states = new HashMap<>();
        try (PrintWriter w = pw("df_" + seed + ".txt")) {
            lookup.lookupOrThrow(Registries.DENSITY_FUNCTION).listElements().sorted(Comparator.comparing(e -> e.key().identifier().toString())).forEach(e -> {
                String path = e.key().identifier().getPath();
                ResourceKey<NoiseGeneratorSettings> pk = presetFor(path);
                RandomState rs = states.computeIfAbsent(pk, k -> state(k, seed));
                DensitySampler s = rs.getSampler(e.value());
                StringBuilder sb = new StringBuilder(e.key().identifier().toString() + " " + presetName(pk));
                sb.append(" range ").append(h(e.value().range().min())).append(' ').append(h(e.value().range().max()));
                sb.append(" axes ").append(e.value().domainAxes());
                sb.append(" pts");
                for (int[] p : POINTS) sb.append(' ').append(h(s.sampleValue(SamplerContext.EMPTY_UNCACHED, p[0], p[1], p[2])));
                for (DensityVolume v : new DensityVolume[]{new DensityVolume(4, 9, 4, -6, -3, 5), new DensityVolume(3, 4, 3, 8, -64, -12, 4, 8, 4)}) {
                    DensityBuffer b = DensityBuffer.createUnpooled(v.size());
                    s.sampleVolume(SamplerContext.EMPTY_UNCACHED, b, v);
                    sb.append(" vol");
                    append(sb, b, v);
                }
                w.println(sb);
            });
        }
    }

    static void synthetic(Path jsonl, long seed) throws IOException {
        RandomState rs = state(NoiseGeneratorSettings.OVERWORLD, seed);
        com.mojang.serialization.DynamicOps<com.google.gson.JsonElement> ops = lookup.createSerializationContext(com.mojang.serialization.JsonOps.INSTANCE);
        DensityVolume[] vols = {new DensityVolume(4, 9, 4, -6, -3, 5), new DensityVolume(3, 4, 3, 8, -64, -12, 4, 8, 4), new DensityVolume(3, 4, 3, 1, -3, 2, 2, 3, 2)};
        int[][] inner = {{-6, -3, 5}, {-5, 0, 6}, {-3, 5, 8}, {-4, 4, 7}, {0, 0, 0}};
        try (PrintWriter w = pw("synthetic_" + seed + ".txt")) {
            int n = 0;
            for (String line : Files.readAllLines(jsonl)) {
                if (line.isBlank()) continue;
                DensityFunction df = DensityFunction.CODEC.parse(ops, com.google.gson.JsonParser.parseString(line)).getOrThrow();
                DensitySampler s = rs.getSampler(df);
                StringBuilder sb = new StringBuilder("f" + n++);
                sb.append(" range ").append(h(df.range().min())).append(' ').append(h(df.range().max()));
                sb.append(" axes ").append(df.domainAxes());
                sb.append(" pts");
                for (int[] p : POINTS) sb.append(' ').append(h(s.sampleValue(SamplerContext.EMPTY_UNCACHED, p[0], p[1], p[2])));
                for (DensityVolume v : vols) {
                    DensityBuffer b = DensityBuffer.createUnpooled(v.size());
                    s.sampleVolume(SamplerContext.EMPTY_UNCACHED, b, v);
                    sb.append(" vol");
                    append(sb, b, v);
                }
                SamplerContext ctx = SamplerContext.builder().enableCaches().build();
                DensityBuffer b = DensityBuffer.createUnpooled(vols[0].size());
                s.sampleVolume(ctx, b, vols[0]);
                sb.append(" cvol");
                append(sb, b, vols[0]);
                sb.append(" cpts");
                for (int[] p : inner) sb.append(' ').append(h(s.sampleValue(ctx, p[0], p[1], p[2])));
                w.println(sb);
            }
        }
    }

    static void finalDensity(ResourceKey<NoiseGeneratorSettings> key, long seed, int[][] chunks) throws IOException {
        NoiseGeneratorSettings set = lookup.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(key).value();
        RandomState rs = state(key, seed);
        DensitySampler fd = rs.getSampler(set.noiseRouter().finalDensity());
        int h = set.noiseSettings().height(), minY = set.noiseSettings().minY();
        for (int[] c : chunks) {
            DensityVolume v = new DensityVolume(16, h, 16, c[0] * 16, minY, c[1] * 16);
            SamplerContext ctx = SamplerContext.builder().enableCaches().build();
            DensityBuffer b = DensityBuffer.createUnpooled(v.size());
            long t0 = System.nanoTime();
            fd.sampleVolume(ctx, b, v);
            long t1 = System.nanoTime();
            bin("final_" + presetName(key) + "_" + seed + "_" + c[0] + "_" + c[1] + ".bin", values(b, v));
            System.out.println("final " + presetName(key) + " " + seed + " " + c[0] + "," + c[1] + " " + (t1 - t0) / 1000 + " us");
        }
    }

    static void params() throws IOException {
        for (Map.Entry<MultiNoiseBiomeSourceParameterList.Preset, Climate.ParameterList<ResourceKey<Biome>>> e : MultiNoiseBiomeSourceParameterList.knownPresets().entrySet()) {
            try (PrintWriter w = pw("params_" + e.getKey().id().getPath() + ".txt")) {
                for (Pair<Climate.ParameterPoint, ResourceKey<Biome>> p : e.getValue().values()) {
                    Climate.ParameterPoint q = p.getFirst();
                    StringBuilder sb = new StringBuilder(p.getSecond().identifier().toString());
                    for (Climate.Parameter c : new Climate.Parameter[]{q.temperature(), q.humidity(), q.continentalness(), q.erosion(), q.depth(), q.weirdness()})
                        sb.append(' ').append(c.min()).append(' ').append(c.max());
                    sb.append(' ').append(q.offset());
                    w.println(sb);
                }
            }
        }
    }

    static String biomeName(Holder<Biome> b) { return b.unwrapKey().get().identifier().toString(); }

    static void biomes(ResourceKey<NoiseGeneratorSettings> key, long seed, int[][] chunks, boolean end, MultiNoiseBiomeSourceParameterList.Preset preset) throws IOException {
        NoiseGeneratorSettings set = lookup.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(key).value();
        RandomState rs = state(key, seed);
        HolderGetter<Biome> biomes = lookup.lookupOrThrow(Registries.BIOME);
        BiomeSource src = end ? TheEndBiomeSource.create(biomes)
            : MultiNoiseBiomeSource.createFromList(new MultiNoiseBiomeSourceParameterList(preset, biomes).parameters());
        int h = set.noiseSettings().height(), minY = set.noiseSettings().minY();
        try (PrintWriter w = pw("biomes_" + presetName(key) + "_" + seed + ".txt")) {
            for (int[] c : chunks) {
                Climate.Sampler sampler = rs.createClimateSampler(SamplerContext.builder().enableCaches().build());
                int qx = c[0] * 4, qz = c[1] * 4, qy = minY >> 2;
                NoiseBiomeResolver res = src.createResolverForChunk(sampler, qx, qy, qz, 4, h >> 2, 4);
                StringBuilder sb = new StringBuilder("chunk " + c[0] + " " + c[1]);
                for (int sy = minY >> 4; sy < (minY + h) >> 4; sy++) {
                    for (int x = 0; x < 4; x++) for (int y = 0; y < 4; y++) for (int z = 0; z < 4; z++)
                        sb.append(' ').append(biomeName(res.getNoiseBiome(qx + x, sy * 4 + y, qz + z)));
                }
                w.println(sb);
                if (!end) {
                    StringBuilder t = new StringBuilder("climate " + c[0] + " " + c[1]);
                    for (int sy = minY >> 4; sy < (minY + h) >> 4; sy++) {
                        for (int x = 0; x < 4; x++) for (int y = 0; y < 4; y++) for (int z = 0; z < 4; z++) {
                            Climate.TargetPoint tp = sampler.sample(qx + x, sy * 4 + y, qz + z);
                            t.append(' ').append(tp.temperature()).append(',').append(tp.humidity()).append(',').append(tp.continentalness())
                                .append(',').append(tp.erosion()).append(',').append(tp.depth()).append(',').append(tp.weirdness());
                        }
                    }
                    w.println(t);
                }
            }
        }
    }

    // ---- The blocks of a chunk ----

    static net.minecraft.world.level.chunk.PalettedContainerFactory pcf;

    static net.minecraft.world.level.chunk.PalettedContainerFactory factory() {
        if (pcf == null) {
            net.minecraft.core.IdMapper<Holder<Biome>> ids = new net.minecraft.core.IdMapper<>();
            lookup.lookupOrThrow(Registries.BIOME).listElements().forEach(h -> ids.add(h));
            Holder<Biome> plains = lookup.lookupOrThrow(Registries.BIOME).getOrThrow(Biomes.PLAINS);
            pcf = new net.minecraft.world.level.chunk.PalettedContainerFactory(
                net.minecraft.world.level.chunk.Strategy.createForBlockStates(net.minecraft.world.level.block.Block.BLOCK_STATE_REGISTRY),
                net.minecraft.world.level.block.Blocks.AIR.defaultBlockState(), null, plains,
                net.minecraft.world.level.chunk.Strategy.createForNoiseBiomes(ids), null,
                net.minecraft.world.level.chunk.Strategy.createForBiomes(ids), null);
        }
        return pcf;
    }

    static final net.minecraft.world.level.StructureManager NO_STRUCTURES = new net.minecraft.world.level.StructureManager(null, null, null) {
        @Override
        public List<net.minecraft.world.level.levelgen.structure.StructureStart> startsForStructure(int x, int z, java.util.function.Predicate<net.minecraft.world.level.levelgen.structure.Structure> m) {
            return List.of();
        }
    };

    record Dim(ResourceKey<NoiseGeneratorSettings> key, String name, BiomeSource src, int minY, int height) {}

    static Dim dim(String which) {
        HolderGetter<Biome> biomes = lookup.lookupOrThrow(Registries.BIOME);
        return switch (which) {
            case "overworld" -> new Dim(NoiseGeneratorSettings.OVERWORLD, which, MultiNoiseBiomeSource.createFromList(new MultiNoiseBiomeSourceParameterList(MultiNoiseBiomeSourceParameterList.Preset.OVERWORLD, biomes).parameters()), -64, 384);
            case "large_biomes" -> new Dim(NoiseGeneratorSettings.LARGE_BIOMES, which, MultiNoiseBiomeSource.createFromList(new MultiNoiseBiomeSourceParameterList(MultiNoiseBiomeSourceParameterList.Preset.OVERWORLD, biomes).parameters()), -64, 384);
            case "amplified" -> new Dim(NoiseGeneratorSettings.AMPLIFIED, which, MultiNoiseBiomeSource.createFromList(new MultiNoiseBiomeSourceParameterList(MultiNoiseBiomeSourceParameterList.Preset.OVERWORLD, biomes).parameters()), -64, 384);
            case "nether" -> new Dim(NoiseGeneratorSettings.NETHER, which, MultiNoiseBiomeSource.createFromList(new MultiNoiseBiomeSourceParameterList(MultiNoiseBiomeSourceParameterList.Preset.NETHER, biomes).parameters()), 0, 256);
            case "end" -> new Dim(NoiseGeneratorSettings.END, which, TheEndBiomeSource.create(biomes), 0, 256);
            default -> throw new IllegalArgumentException(which);
        };
    }

    static class World {
        final Dim d;
        final long seed;
        final NoiseBasedChunkGenerator gen;
        final RandomState rs;
        final net.minecraft.world.level.LevelHeightAccessor hacc;
        final Map<Long, net.minecraft.world.level.chunk.ProtoChunk> biomeChunks = new java.util.concurrent.ConcurrentHashMap<>();

        World(Dim d, long seed) {
            this.d = d;
            this.seed = seed;
            this.gen = new NoiseBasedChunkGenerator(d.src(), lookup.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(d.key()));
            this.rs = state(d.key(), seed);
            this.hacc = net.minecraft.world.level.LevelHeightAccessor.create(d.minY(), d.height());
        }

        net.minecraft.world.level.chunk.ProtoChunk fresh(int cx, int cz) {
            net.minecraft.world.level.chunk.ProtoChunk c = new net.minecraft.world.level.chunk.ProtoChunk(new net.minecraft.world.level.ChunkPos(cx, cz), net.minecraft.world.level.chunk.UpgradeData.EMPTY, hacc, factory(), null);
            c.setPersistedStatus(net.minecraft.world.level.chunk.status.ChunkStatus.BIOMES);
            return c;
        }

        net.minecraft.world.level.chunk.ProtoChunk withNoiseBiomes(int cx, int cz) {
            net.minecraft.world.level.chunk.ProtoChunk c = fresh(cx, cz);
            gen.createNoiseBiomes(rs, net.minecraft.world.level.levelgen.blending.Blender.empty(), c, factory()).join();
            return c;
        }

        /** A new chunk with the biome of each of its blocks, which its neighbours have a say in. */
        net.minecraft.world.level.chunk.ProtoChunk target(int cx, int cz) {
            NoiseBiomeChunk[] n = new NoiseBiomeChunk[9];
            for (int dx = -1; dx <= 1; dx++) for (int dz = -1; dz <= 1; dz++)
                n[(dx + 1) * 3 + dz + 1] = biomeChunks.computeIfAbsent(net.minecraft.world.level.ChunkPos.pack(cx + dx, cz + dz),
                    k -> withNoiseBiomes(net.minecraft.world.level.ChunkPos.getX(k), net.minecraft.world.level.ChunkPos.getZ(k))).getNoiseBiomeChunk();
            net.minecraft.world.level.chunk.ProtoChunk c = fresh(cx, cz);
            gen.createBiomes((qx, qy, qz) -> n[((qx >> 2) - cx + 1) * 3 + (qz >> 2) - cz + 1].getNoiseBiome(qx, qy, qz), rs, c).join();
            return c;
        }
    }

    static String stateName(net.minecraft.world.level.block.state.BlockState s) {
        String n = net.minecraft.core.registries.BuiltInRegistries.BLOCK.getKey(s.getBlock()).toString();
        if (s == s.getBlock().defaultBlockState()) return n;
        return n + "[" + s.getValues().map(Object::toString).collect(java.util.stream.Collectors.joining(",")) + "]";
    }

    static void dumpChunk(String base, net.minecraft.world.level.chunk.ProtoChunk c) throws IOException {
        Heightmap.primeHeightmaps(c, EnumSet.of(Heightmap.Types.WORLD_SURFACE_WG, Heightmap.Types.OCEAN_FLOOR_WG));
        Map<net.minecraft.world.level.block.state.BlockState, Integer> pal = new LinkedHashMap<>();
        int minY = c.getMinY(), h = c.getHeight();
        ByteBuffer b = ByteBuffer.allocate(16 * 16 * h * 2 + 256 * 8).order(ByteOrder.LITTLE_ENDIAN);
        net.minecraft.core.BlockPos.MutableBlockPos p = new net.minecraft.core.BlockPos.MutableBlockPos();
        int bx = c.getPos().getMinBlockX(), bz = c.getPos().getMinBlockZ();
        for (int y = minY; y < minY + h; y++)
            for (int z = 0; z < 16; z++)
                for (int x = 0; x < 16; x++) {
                    var s = c.getBlockState(p.set(bx + x, y, bz + z));
                    Integer i = pal.computeIfAbsent(s, k -> pal.size());
                    b.putShort((short) (int) i);
                }
        for (Heightmap.Types t : new Heightmap.Types[]{Heightmap.Types.WORLD_SURFACE_WG, Heightmap.Types.OCEAN_FLOOR_WG})
            for (int z = 0; z < 16; z++) for (int x = 0; x < 16; x++) b.putInt(c.getOrCreateHeightmapUnprimed(t).getFirstAvailable(x, z));
        Files.write(out.resolve(base + ".bin"), b.array());
        try (PrintWriter w = pw(base + ".pal")) {
            for (var s : pal.keySet()) w.println(stateName(s));
        }
        // Marks for the first tick: (section << 16) | place in it, sorted, each once.
        TreeSet<Integer> pp = new TreeSet<>();
        it.unimi.dsi.fastutil.shorts.ShortList[] lists = c.getPostProcessing();
        for (int i = 0; i < lists.length; i++) if (lists[i] != null) for (short s : lists[i]) pp.add(i << 16 | (s & 0xFFFF));
        try (PrintWriter w = pw(base + ".pp")) {
            for (int v : pp) w.println(v);
        }
    }

    /** The biome of every block, in the order of the blocks: a line of names, then a byte a block. */
    static void dumpBiomes(String base, net.minecraft.world.level.chunk.ProtoChunk c) throws IOException {
        Map<String, Integer> pal = new LinkedHashMap<>();
        byte[] b = new byte[256 * c.getHeight()];
        int i = 0, bx = c.getPos().getMinBlockX(), bz = c.getPos().getMinBlockZ();
        for (int y = c.getMinY(); y < c.getMinY() + c.getHeight(); y++)
            for (int z = 0; z < 16; z++)
                for (int x = 0; x < 16; x++) b[i++] = (byte) (int) pal.computeIfAbsent(biomeName(c.getBiome(bx + x, y, bz + z)), k -> pal.size());
        try (OutputStream o = new BufferedOutputStream(Files.newOutputStream(out.resolve(base + ".bio")))) {
            o.write((String.join(" ", pal.keySet()) + "\n").getBytes(java.nio.charset.StandardCharsets.UTF_8));
            o.write(b);
        }
    }

    /** The noise column of the middle of a chunk and its two neighbours, as a structure asks for it. */
    static void dumpColumns(World w, int cx, int cz, String base) throws IOException {
        try (PrintWriter o = pw(base + ".col")) {
            for (int[] p : new int[][]{{0, 0}, {8, 8}, {15, 3}}) {
                int x = cx * 16 + p[0], z = cz * 16 + p[1];
                NoiseColumn c = w.gen.getBaseColumn(x, z, w.hacc, w.rs);
                StringBuilder sb = new StringBuilder(x + " " + z + " " + c.minBlockY() + " " + c.topBlockY() + " " + c.findTopSolidBlockY() + " ");
                for (int y = 0; y < c.sizeY(); y++) {
                    var s = c.getBlockForIndex(y);
                    sb.append(s == NoiseColumn.SOLID ? 'S' : s.isAir() ? '.' : s.is(net.minecraft.world.level.block.Blocks.LAVA) ? 'L' : 'W');
                }
                o.println(sb);
            }
        }
    }

    /** The chunk by the step of the game, then the same without its caves: what differs tells which half is wrong. */
    static void terrainOf(World w, int cx, int cz, String base) throws Exception {
        var blender = net.minecraft.world.level.levelgen.blending.Blender.empty();
        var chunk = w.target(cx, cz);
        dumpBiomes(base, chunk);
        dumpColumns(w, cx, cz, base);
        Set<Holder<Biome>> possible = chunk.collectBiomesInPalette(new HashSet<>());
        w.gen.buildTerrain(chunk, blender, w.rs, NO_STRUCTURES, null, possible).join();
        dumpChunk(base + "_full", chunk);

        var bare = w.target(cx, cz);
        NoiseGeneratorSettings set = lookup.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(w.d.key()).value();
        NoiseSettings ns = set.noiseSettings().clampToHeightAccessor(bare.getHeightAccessorForGeneration());
        DensityVolume volume = new DensityVolume(16, ns.height(), 16, cx * 16, ns.minY(), cz * 16);
        Method noise = NoiseBasedChunkGenerator.class.getDeclaredMethod("createNoiseChunk", RandomState.class, DensityVolume.class, net.minecraft.util.context.ContextMap.class);
        noise.setAccessible(true);
        var fields = net.minecraft.util.context.ContextMap.builder().set(Beardifier.CONTEXT_KEY, Beardifier.forStructuresInChunk(NO_STRUCTURES, bare.getPos())).build();
        try (NoiseChunk nc = (NoiseChunk) noise.invoke(w.gen, w.rs, volume, fields)) {
            new ChunkTerrainBuilder(w.rs, nc.cachingSamplers(), nc.volumeWithBlocks(), set.materialRule().value(), bare, possible).fillChunk(bare, nc, null);
        }
        dumpChunk(base + "_uncarved", bare);
    }

    static String biomeAt(World w, NoiseBiomeResolver r, int cx, int qy, int cz) {
        return biomeName(r.getNoiseBiome(cx * 4 + 2, qy, cz * 4 + 2));
    }

    /** The first chunks, in a coarse spiral, which have the wanted biomes at their centre. */
    static List<int[]> findBiomes(World w, String[] wanted, int[] qys) {
        NoiseBiomeResolver r = w.d.src().createUncachedResolver(w.rs);
        Map<String, int[]> found = new LinkedHashMap<>();
        for (int ring = 0; ring <= 160 && found.size() < wanted.length; ring++) {
            for (int a = -ring; a <= ring; a++) for (int s = 0; s < 4; s++) {
                int cx = s == 0 ? a : s == 1 ? ring : s == 2 ? -a : -ring;
                int cz = s == 0 ? -ring : s == 1 ? a : s == 2 ? ring : -a;
                cx *= 3;
                cz *= 3;
                for (int qy : qys) {
                    String b = biomeAt(w, r, cx, qy, cz);
                    for (String t : wanted) if (b.equals("minecraft:" + t) && !found.containsKey(t)) found.put(t, new int[]{cx, cz});
                }
            }
        }
        for (var e : found.entrySet()) System.out.println("biome " + e.getKey() + " " + e.getValue()[0] + "," + e.getValue()[1]);
        return new ArrayList<>(found.values());
    }

    /** The tags of the blocks, which only a server reads. */
    static void bindBlockTags() {
        var data = new net.minecraft.server.packs.resources.MultiPackResourceManager(net.minecraft.server.packs.PackType.SERVER_DATA,
            List.of(net.minecraft.server.packs.repository.ServerPacksSource.createVanillaPackSource().fullResources()));
        var known = net.minecraft.core.RegistryAccess.fromRegistryOfRegistries(net.minecraft.core.registries.BuiltInRegistries.REGISTRY);
        for (var tags : net.minecraft.tags.TagLoader.loadTagsForExistingRegistries(data, known)) tags.apply();
    }

    static void terrain() throws Exception {
        bindBlockTags();
        List<String> list = new ArrayList<>();
        int[][] std = {{0, 0}, {-1, -1}, {5, -7}, {200000, -150000}, {-37, 12}};
        for (long seed : SEEDS) {
            World w = new World(dim("overworld"), seed);
            List<int[]> chunks = new ArrayList<>(Arrays.asList(std));
            if (seed == 0L) {
                chunks.addAll(findBiomes(w, new String[]{"eroded_badlands", "badlands", "wooded_badlands", "frozen_ocean", "deep_frozen_ocean",
                    "mangrove_swamp", "swamp", "frozen_peaks", "jagged_peaks", "snowy_slopes", "grove", "desert", "mushroom_fields",
                    "windswept_gravelly_hills", "windswept_savanna", "stony_shore", "stony_peaks", "warm_ocean", "old_growth_pine_taiga",
                    "ice_spikes", "dappled_forest", "beach", "windswept_hills"}, new int[]{16}));
                chunks.addAll(findBiomes(w, new String[]{"sulfur_caves", "dripstone_caves", "lush_caves", "deep_dark", "ice_caves"}, new int[]{0, -8}));
            } else {
                chunks.addAll(findBiomes(w, new String[]{"eroded_badlands", "frozen_ocean", "deep_frozen_ocean", "mangrove_swamp"}, new int[]{16}));
                chunks.addAll(findBiomes(w, new String[]{"ice_caves", "sulfur_caves"}, new int[]{0, -8}));
            }
            for (int[] c : chunks) list.add("overworld " + seed + " " + c[0] + " " + c[1]);
        }
        long b = SEEDS[1], c = SEEDS[2];
        list.addAll(List.of("nether 0 0 0", "nether 0 -3 2", "nether 0 40 -25", "end 0 0 0", "end 0 80 -60", "end 0 -70 3",
            "large_biomes 0 0 0", "amplified 0 0 0", "amplified 0 -3 2",
            // Biomes the others do not have.
            "overworld 0 162 -84", "overworld 0 -117 15", "overworld 0 18 3", "overworld 0 -75 99", "overworld 0 -21 -21",
            "overworld 0 15 -48", "overworld 0 24 180", "overworld 0 -183 180", "overworld 0 42 -6", "overworld 0 -129 3",
            "overworld 0 -93 60", "nether 0 3 3", "nether 0 15 18", "end 0 45 51", "end 0 45 48",
            // Other seeds, far from the origin and on its negative side.
            "nether " + b + " -24 30", "nether " + b + " -200000 150000", "nether " + c + " 3 -33", "nether " + c + " 125000 -90000",
            "end " + b + " -48 48", "end " + b + " -200000 150000", "end " + c + " 18 69", "end " + c + " 125000 -90000",
            "large_biomes " + b + " -200000 -150000", "large_biomes " + c + " -21 -37", "large_biomes " + c + " 150000 -200000",
            "amplified " + b + " -200000 -150000", "amplified " + c + " -21 -37", "amplified " + c + " 150000 -200000"));
        Map<String, World> worlds = new HashMap<>();
        try (PrintWriter w = pw("terrain_list.txt")) {
            for (String l : list) w.println(l);
        }
        for (String l : list) {
            String[] p = l.split(" ");
            long seed = Long.parseLong(p[1]);
            World w = worlds.computeIfAbsent(p[0] + seed, k -> new World(dim(p[0]), seed));
            int cx = Integer.parseInt(p[2]), cz = Integer.parseInt(p[3]);
            long t0 = System.nanoTime();
            terrainOf(w, cx, cz, "terrain_" + p[0] + "_" + seed + "_" + cx + "_" + cz);
            System.out.println("terrain " + l + " " + (System.nanoTime() - t0) / 1000 + " us");
        }
    }

    public static void main(String[] args) throws Exception {
        out = Paths.get(args[0]);
        Files.createDirectories(out);
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        lookup = VanillaRegistries.createWorldLookup();
        if (args.length > 1 && args[1].equals("terrain")) {
            terrain();
            System.out.println("ok");
            return;
        }
        if (args.length > 1 && args[1].equals("column")) {
            for (long seed : SEEDS) {
                NoiseGeneratorSettings set = lookup.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.OVERWORLD).value();
                RandomState rs = state(NoiseGeneratorSettings.OVERWORLD, seed);
                DensitySampler fd = rs.getSampler(set.noiseRouter().finalDensity());
                int[][] cols = {{0, 0}, {5, -3}, {-17, 33}, {1001, -999}, {-3000001, 2999999}};
                List<Float> all = new ArrayList<>();
                for (int[] c : cols) {
                    DensityVolume v = new DensityVolume(1, 384, 1, c[0], -64, c[1]);
                    DensityBuffer b = DensityBuffer.createUnpooled(v.size());
                    fd.sampleVolume(SamplerContext.builder().enableCaches().build(), b, v);
                    for (int i = 0; i < v.size(); i++) all.add(b.get(i));
                }
                float[] f = new float[all.size()];
                for (int i = 0; i < f.length; i++) f[i] = all.get(i);
                bin("columns_" + seed + ".bin", f);
            }
            System.out.println("ok");
            return;
        }
        if (args.length > 1 && args[1].equals("zoom")) {
            try (PrintWriter w = pw("zoom.txt")) {
                for (long seed : SEEDS) {
                    int[] q = new int[3];
                    BiomeManager bm = new BiomeManager((x, y, z) -> { q[0] = x; q[1] = y; q[2] = z; return null; }, BiomeManager.obfuscateSeed(seed));
                    for (int x = -9; x <= 9; x += 2) for (int y = -70; y <= 70; y += 7) for (int z = -9; z <= 9; z += 3) {
                        bm.getBiome(x * 37 + 5, y, z * 41 - 3);
                        w.println(seed + " " + (x * 37 + 5) + " " + y + " " + (z * 41 - 3) + " " + q[0] + " " + q[1] + " " + q[2]);
                    }
                }
            }
            System.out.println("ok");
            return;
        }
        if (args.length > 1 && args[1].equals("densities")) {
            for (long seed : SEEDS) synthetic(out.resolve("synthetic.jsonl"), seed);
            System.out.println("ok");
            return;
        }
        rng();
        params();
        for (long seed : SEEDS) {
            noises(seed);
            densities(seed);
        }
        int[][] chunks = {{0, 0}, {-1, -1}, {5, -7}, {200000, -150000}, {-37, 12}};
        for (long seed : SEEDS) finalDensity(NoiseGeneratorSettings.OVERWORLD, seed, chunks);
        int[][] few = {{0, 0}, {-3, 2}};
        finalDensity(NoiseGeneratorSettings.LARGE_BIOMES, 0L, few);
        finalDensity(NoiseGeneratorSettings.AMPLIFIED, 0L, few);
        finalDensity(NoiseGeneratorSettings.NETHER, 0L, few);
        finalDensity(NoiseGeneratorSettings.END, 0L, new int[][]{{0, 0}, {80, -60}});
        int[][] bchunks = {{0, 0}, {-1, -1}, {5, -7}, {200000, -150000}, {-37, 12}, {64, 64}, {-500, 300}};
        for (long seed : SEEDS) biomes(NoiseGeneratorSettings.OVERWORLD, seed, bchunks, false, MultiNoiseBiomeSourceParameterList.Preset.OVERWORLD);
        biomes(NoiseGeneratorSettings.LARGE_BIOMES, 0L, bchunks, false, MultiNoiseBiomeSourceParameterList.Preset.OVERWORLD);
        biomes(NoiseGeneratorSettings.NETHER, 0L, bchunks, false, MultiNoiseBiomeSourceParameterList.Preset.NETHER);
        biomes(NoiseGeneratorSettings.END, 0L, new int[][]{{0, 0}, {80, -60}, {-100, 3}, {70, 70}}, true, null);
        System.out.println("ok");
    }
}

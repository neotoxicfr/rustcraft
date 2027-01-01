// The decoration of a chunk by the installed game, for the bit-exact tests of rc-worldgen: 3x3 chunks are
// given their terrain, then the central one alone is decorated; what is written before and after, and what each
// feature changed (`.trace`). No structures. It only calls the game, as a mod would, a pretended region around
// it. Run by probe.py; DECOR_DIM=nether or end for these dimensions.
//
//     DecorationProbe FOLDER SEED:CX:CZ...                    each of these chunks
//     DecorationProbe FOLDER force:FEATURE:TRIES SEED:CX:CZ...   one feature, tried again and again, instead
//     DecorationProbe FOLDER mix:NAME:BIOME:FEATURE=TRIES,...[:LITTER] SEED:CX:CZ...   several, one after the other,
//                                                             in this biome everywhere; LITTER: blocks, any state of
//                                                             which takes one cell in three from y = -60 to -21
//     DecorationProbe FOLDER area:SEED:X0:Z0:X1:Z1            chunks one after the other, row by row, x growing
//     DecorationProbe FOLDER structures:SEED:RADIUS           the structures that start around the origin, not placed

import java.io.*;
import java.lang.reflect.*;
import java.nio.*;
import java.nio.file.*;
import java.util.*;
import java.util.function.*;

import com.mojang.serialization.Lifecycle;
import net.minecraft.SharedConstants;
import net.minecraft.core.*;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.util.RandomSource;
import net.minecraft.world.flag.FeatureFlags;
import net.minecraft.world.level.*;
import net.minecraft.world.level.biome.*;
import net.minecraft.world.level.block.*;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.chunk.*;
import net.minecraft.world.level.chunk.status.ChunkStatus;
import net.minecraft.world.level.dimension.BuiltinDimensionTypes;
import net.minecraft.world.level.dimension.DimensionType;
import net.minecraft.world.level.levelgen.*;
import net.minecraft.world.level.levelgen.blending.Blender;
import net.minecraft.world.level.levelgen.structure.Structure;
import net.minecraft.world.level.levelgen.placement.PlacedFeature;
import net.minecraft.world.level.lighting.LevelLightEngine;
import net.minecraft.world.level.storage.LevelData;
import net.minecraft.world.ticks.WorldGenTickAccess;

public class DecorationProbe {
    static final boolean NETHER = "nether".equals(System.getenv("DECOR_DIM"));
    static final boolean END = "end".equals(System.getenv("DECOR_DIM"));
    static final int MIN_Y = NETHER || END ? 0 : -64, HEIGHT = NETHER || END ? 256 : 384, SIZE = 16 * HEIGHT * 16, SEA = NETHER ? 32 : END ? 0 : 63;
    static HolderLookup.Provider lookup;
    static List<Holder<Biome>> biomeList = new ArrayList<>();
    static Map<Holder<Biome>, Integer> biomeIndex = new HashMap<>();
    static PalettedContainerFactory factory;
    static RegistryAccess access;
    static RegistryAccess.Frozen WORLD;
    static Object FAKE_LEVEL;

    /// A pretended level, which only gives its generator.
    static Object fakeLevel(ChunkGenerator gen) throws Exception {
        java.lang.reflect.Field uf = sun.misc.Unsafe.class.getDeclaredField("theUnsafe");
        uf.setAccessible(true);
        sun.misc.Unsafe u = (sun.misc.Unsafe) uf.get(null);
        Object level = u.allocateInstance(net.minecraft.server.level.ServerLevel.class);
        Object cache = u.allocateInstance(net.minecraft.server.level.ServerChunkCache.class);
        Object map = u.allocateInstance(net.minecraft.server.level.ChunkMap.class);
        Object ctx = new net.minecraft.world.level.chunk.status.WorldGenContext(null, gen, null, null, null, null);
        u.putObject(map, u.objectFieldOffset(net.minecraft.server.level.ChunkMap.class.getDeclaredField("worldGenContext")), ctx);
        u.putObject(cache, u.objectFieldOffset(net.minecraft.server.level.ServerChunkCache.class.getDeclaredField("chunkMap")), map);
        u.putObject(map, u.objectFieldOffset(net.minecraft.server.level.ChunkMap.class.getDeclaredField("entityMap")), new it.unimi.dsi.fastutil.ints.Int2ObjectOpenHashMap<>());
        u.putObject(level, u.objectFieldOffset(net.minecraft.server.level.ServerLevel.class.getDeclaredField("chunkSource")), cache);
        Object server = u.allocateInstance(net.minecraft.server.dedicated.DedicatedServer.class);
        Object wd = java.lang.reflect.Proxy.newProxyInstance(DecorationProbe.class.getClassLoader(), new Class<?>[]{net.minecraft.world.level.storage.WorldData.class},
            (px, m, a2) -> m.getName().equals("enabledFeatures") ? FeatureFlags.DEFAULT_FLAGS : null);
        u.putObject(server, u.objectFieldOffset(net.minecraft.server.MinecraftServer.class.getDeclaredField("worldData")), wd);
        u.putObject(level, u.objectFieldOffset(net.minecraft.server.level.ServerLevel.class.getDeclaredField("server")), server);
        return level;
    }
    static DimensionType overworldType;

    /// What names the files, the biome put everywhere (null: those of the terrain), the features and their tries.
    static String FORCE = null, FORCED_BIOME = null;
    static final Map<String, Integer> TRIES = new LinkedHashMap<>();
    static final List<BlockState> LITTER = new ArrayList<>();

    /// Each placed feature, again and again: feature seeds (decoration, 1000 + k, 99).
    static void forcePlace(NoiseBasedChunkGenerator gen, Region region, ProtoChunk chunk) {
        BlockPos corner = chunk.getPos().getWorldPosition().atY(MIN_Y);
        WorldgenRandom draws = new WorldgenRandom(new XoroshiroRandomSource(0L));
        long ofChunk = draws.setDecorationSeed(region.seed, corner.getX(), corner.getZ());
        var placer = new net.minecraft.world.level.levelgen.placement.FeaturePlacer(region.self, gen);
        TRIES.forEach((name, tries) -> {
            PlacedFeature wanted = access.lookupOrThrow(Registries.PLACED_FEATURE).getValue(Identifier.parse(name));
            for (int k = 0; k < tries; k++) {
                region.self.setCurrentlyGenerating(() -> " / " + name + "]");
                draws.setFeatureSeed(ofChunk, 1000 + k, 99);
                placer.placeWithBiomeCheck(wanted, draws, corner);
            }
        });
        region.self.setCurrentlyGenerating(null);
    }

    static String shortName(String s) {
        if (s == null) return "-";
        int i = s.indexOf(" / ");
        int j = s.indexOf(']', i);
        return i < 0 || j < 0 ? s.replace(' ', '_') : s.substring(i + 3, j);
    }

    static String name(Holder<Biome> b) { return b.unwrapKey().get().identifier().toString(); }

    // ---- A pretended region of generation: what the features ask of theirs, no more ----
    static class Region implements InvocationHandler {
        final Map<Long, ProtoChunk> chunks;
        final ChunkPos center;
        final long seed;
        final RandomSource random;
        final BiomeSource source;
        final RandomState rs;
        final WorldGenTickAccess<Block> blockTicks;
        final WorldGenTickAccess<net.minecraft.world.level.material.Fluid> fluidTicks;
        WorldGenLevel self;
        Supplier<String> current;
        Consumer<String> onFeature;
        long subTick;

        Region(Map<Long, ProtoChunk> chunks, ChunkPos center, long seed, RandomState rs, BiomeSource source) {
            this.chunks = chunks;
            this.center = center;
            this.seed = seed;
            this.rs = rs;
            this.source = source;
            this.random = rs.getOrCreateRandomFactory(Identifier.withDefaultNamespace("worldgen_region_random")).at(center.getWorldPosition());
            this.self = (WorldGenLevel) Proxy.newProxyInstance(DecorationProbe.class.getClassLoader(), new Class<?>[]{WorldGenLevel.class}, this);
            this.blockTicks = new WorldGenTickAccess<>(p -> chunk(p).getBlockTicks());
            this.fluidTicks = new WorldGenTickAccess<>(p -> chunk(p).getFluidTicks());
        }

        ProtoChunk chunk(int cx, int cz) {
            ProtoChunk c = chunks.get(ChunkPos.pack(cx, cz));
            if (c == null) throw new IllegalStateException("chunk out of the region " + cx + "," + cz + " (centre " + center + ")");
            return c;
        }

        ProtoChunk chunk(BlockPos p) { return chunk(p.getX() >> 4, p.getZ() >> 4); }

        boolean inWriteZone(BlockPos p) {
            return Math.abs((p.getX() >> 4) - center.x()) <= 1 && Math.abs((p.getZ() >> 4) - center.z()) <= 1;
        }

        static final LevelData LEVEL_DATA = (LevelData) Proxy.newProxyInstance(DecorationProbe.class.getClassLoader(), new Class<?>[]{LevelData.class}, (p, m, a) -> {
            Class<?> r = m.getReturnType();
            if (r == long.class) return 0L;
            if (r == int.class) return 0;
            if (r == boolean.class) return false;
            if (r == float.class) return 0f;
            return null;
        });

        @Override
        public Object invoke(Object proxy, Method m, Object[] a) throws Throwable {
            String n = m.getName();
            int argc = a == null ? 0 : a.length;
            switch (n) {
                case "hashCode": return System.identityHashCode(proxy);
                case "equals": return proxy == a[0];
                case "toString": return "Region" + center;
                case "getSeed": return seed;
                case "getRandom": return random;
                case "getUncachedBiome": return new BiomeManager(source.createUncachedResolver(rs), BiomeManager.obfuscateSeed(seed)).getBiome((int) a[0], (int) a[1], (int) a[2]);
                case "getLightEngine": return LevelLightEngine.EMPTY;
                case "getSkyDarken": return 0;
                case "isClientSide": return false;
                case "getSeaLevel": return SEA;
                case "dimensionType": return overworldType;
                case "registryAccess": return access;
                case "enabledFeatures": return FeatureFlags.DEFAULT_FLAGS;
                case "getLevelData": return LEVEL_DATA;
                case "getLevel": return FAKE_LEVEL;
                case "getServer": return null;
                case "nextSubTickCount": return subTick++;
                case "getBlockTicks": return blockTicks;
                case "getFluidTicks": return fluidTicks;
                case "players": return Collections.emptyList();
                case "getNearestPlayer": return null;
                case "playSound": case "addParticle": case "levelEvent": case "gameEvent": return null;
                case "setCurrentlyGenerating": {
                    current = (Supplier<String>) a[0];
                    if (onFeature != null) onFeature.accept(current == null ? null : current.get());
                    return null;
                }
                case "hasChunk": return chunks.containsKey(ChunkPos.pack((int) a[0], (int) a[1]));
                case "getChunk":
                    if (argc == 4) return chunk((int) a[0], (int) a[1]);
                    if (argc == 2 && a[0] instanceof Integer) return chunk((int) a[0], (int) a[1]);
                    break;
                case "getBlockState": return chunk((BlockPos) a[0]).getBlockState((BlockPos) a[0]);
                case "getFluidState": return chunk((BlockPos) a[0]).getFluidState((BlockPos) a[0]);
                case "isStateAtPosition": return ((java.util.function.Predicate<BlockState>) a[1]).test(chunk((BlockPos) a[0]).getBlockState((BlockPos) a[0]));
                case "isFluidAtPosition": return ((java.util.function.Predicate<Object>) a[1]).test(chunk((BlockPos) a[0]).getFluidState((BlockPos) a[0]));
                case "getHeight":
                    if (argc == 3) {
                        int x = (int) a[1], z = (int) a[2];
                        return chunk(x >> 4, z >> 4).getHeight((Heightmap.Types) a[0], x & 15, z & 15) + 1;
                    }
                    if (argc == 0) return HEIGHT;
                    break;
                case "getMinY": return MIN_Y;
                case "ensureCanWrite": return inWriteZone((BlockPos) a[0]);
                case "setBlock":
                    if (argc == 4) return write((BlockPos) a[0], (BlockState) a[1]);
                    break;
                case "removeBlock": return write((BlockPos) a[0], Blocks.AIR.defaultBlockState());
                case "getBlockEntity":
                    if (argc == 1) return chunk((BlockPos) a[0]).getBlockEntity((BlockPos) a[0]);
                    break;
                case "getEntities": return Collections.emptyList();
                case "addFreshEntity": return true;
            }
            if (m.isDefault()) return InvocationHandler.invokeDefault(proxy, m, a);
            throw new UnsupportedOperationException("not pretended: " + m);
        }

        /// The tests read blocks and heights. A feature which fills what it has just placed (a chest, a spawner)
        /// also needs its block entity: a real one, made at once. No mark for the first tick: nothing reads them.
        boolean write(BlockPos at, BlockState placed) {
            if (inWriteZone(at)) {
                ProtoChunk held = chunk(at);
                held.setBlockState(at, placed, 0);
                held.removeBlockEntity(at);
                if (placed.getBlock() instanceof EntityBlock kind) {
                    BlockEntity made = kind.newBlockEntity(at.immutable(), placed);
                    if (made != null) held.setBlockEntity(made);
                }
                return true;
            }
            return false;
        }
    }

    // ---- Generation ----
    static ProtoChunk newChunk(ChunkPos p) {
        return new ProtoChunk(p, UpgradeData.EMPTY, LevelHeightAccessor.create(MIN_Y, HEIGHT), factory, null);
    }

    static final Heightmap.Types[] FINAL = {Heightmap.Types.WORLD_SURFACE, Heightmap.Types.OCEAN_FLOOR, Heightmap.Types.MOTION_BLOCKING, Heightmap.Types.MOTION_BLOCKING_NO_LEAVES};
    static final Heightmap.Types[] WG = {Heightmap.Types.WORLD_SURFACE_WG, Heightmap.Types.OCEAN_FLOOR_WG};

    static void writeBlocks(DataOutputStream o, ProtoChunk c) throws IOException {
        BlockPos.MutableBlockPos p = new BlockPos.MutableBlockPos();
        ByteBuffer b = ByteBuffer.allocate(SIZE * 2).order(ByteOrder.LITTLE_ENDIAN);
        for (int y = MIN_Y; y < MIN_Y + HEIGHT; y++)
            for (int z = 0; z < 16; z++)
                for (int x = 0; x < 16; x++) {
                    p.set(c.getPos().getMinBlockX() + x, y, c.getPos().getMinBlockZ() + z);
                    b.putShort((short) Block.BLOCK_STATE_REGISTRY.getId(c.getBlockState(p)));
                }
        o.write(b.array());
    }

    static void writeHeights(DataOutputStream o, ProtoChunk c, Heightmap.Types[] types) throws IOException {
        ByteBuffer b = ByteBuffer.allocate(types.length * 256 * 2).order(ByteOrder.LITTLE_ENDIAN);
        for (Heightmap.Types t : types)
            for (int z = 0; z < 16; z++)
                for (int x = 0; x < 16; x++) b.putShort((short) (c.getHeight(t, x, z) + 1));
        o.write(b.array());
    }

    static void writeBiomes(DataOutputStream o, ProtoChunk c) throws IOException {
        int qx0 = c.getPos().x() * 4, qz0 = c.getPos().z() * 4;
        for (int qy = MIN_Y >> 2; qy < (MIN_Y + HEIGHT) >> 2; qy++)
            for (int qz = 0; qz < 4; qz++)
                for (int qx = 0; qx < 4; qx++) o.writeByte(biomeIndex.get(c.getNoiseBiomeChunk().getNoiseBiome(qx0 + qx, qy, qz0 + qz)));
        byte[] each = new byte[SIZE];
        int i = 0;
        for (int y = MIN_Y; y < MIN_Y + HEIGHT; y++)
            for (int z = 0; z < 16; z++)
                for (int x = 0; x < 16; x++) each[i++] = (byte) (int) biomeIndex.get(c.getBiome(qx0 * 4 + x, y, qz0 * 4 + z));
        o.write(each);
    }

    /// Biomes, then terrain, of the chunks given; the biomes of the chunks around count for their edges.
    static void terrain(NoiseBasedChunkGenerator gen, RandomState rs, StructureManager sm, Collection<ProtoChunk> chunks) {
        Map<Long, NoiseBiomeChunk> noise = new HashMap<>();
        NoiseBiomeResolver around = (qx, qy, qz) -> noise.computeIfAbsent(ChunkPos.pack(qx >> 2, qz >> 2), k -> {
            ProtoChunk c = newChunk(new ChunkPos(qx >> 2, qz >> 2));
            gen.createNoiseBiomes(rs, Blender.empty(), c, factory).join();
            return c.getNoiseBiomeChunk();
        }).getNoiseBiome(qx, qy, qz);
        for (ProtoChunk c : chunks) {
            c.setPersistedStatus(ChunkStatus.STRUCTURE_REFERENCES);
            gen.createNoiseBiomes(rs, Blender.empty(), c, factory).join();
            noise.put(c.getPos().pack(), c.getNoiseBiomeChunk());
            c.setPersistedStatus(ChunkStatus.NOISE_BIOMES);
        }
        for (ProtoChunk c : chunks) {
            gen.createBiomes(around, rs, c).join();
            c.setPersistedStatus(ChunkStatus.BIOMES);
            gen.buildTerrain(c, Blender.empty(), rs, sm, null, c.collectBiomesInPalette(new HashSet<>())).join();
            c.setPersistedStatus(ChunkStatus.TERRAIN);
            Heightmap.primeHeightmaps(c, EnumSet.of(Heightmap.Types.MOTION_BLOCKING, Heightmap.Types.MOTION_BLOCKING_NO_LEAVES, Heightmap.Types.OCEAN_FLOOR, Heightmap.Types.WORLD_SURFACE,
                Heightmap.Types.OCEAN_FLOOR_WG, Heightmap.Types.WORLD_SURFACE_WG));
        }
    }

    static int[][] snapshot(Region r) {
        int[][] s = new int[9][];
        BlockPos.MutableBlockPos p = new BlockPos.MutableBlockPos();
        int k = 0;
        for (int dz = -1; dz <= 1; dz++)
            for (int dx = -1; dx <= 1; dx++) {
                ProtoChunk c = r.chunk(r.center.x() + dx, r.center.z() + dz);
                int[] a = new int[SIZE];
                int i = 0;
                for (int y = MIN_Y; y < MIN_Y + HEIGHT; y++)
                    for (int z = 0; z < 16; z++)
                        for (int x = 0; x < 16; x++) {
                            p.set(c.getPos().getMinBlockX() + x, y, c.getPos().getMinBlockZ() + z);
                            a[i++] = Block.BLOCK_STATE_REGISTRY.getId(c.getBlockState(p));
                        }
                s[k++] = a;
            }
        return s;
    }

    static void decorate(Path out, NoiseBasedChunkGenerator gen, BiomeSource src, long seed, int cx, int cz) throws Exception {
        RandomState rs = RandomState.createForGenerator(lookup.lookupOrThrow(Registries.NOISE), seed, gen, LevelHeightAccessor.create(MIN_Y, HEIGHT));
        Map<Long, ProtoChunk> chunks = new LinkedHashMap<>();
        ChunkPos center = new ChunkPos(cx, cz);
        Region region = new Region(chunks, center, seed, rs, src);
        StructureManager sm = new StructureManager(region.self, new WorldOptions(seed, false, false), null);
        for (int dz = -1; dz <= 1; dz++)
            for (int dx = -1; dx <= 1; dx++) {
                ProtoChunk c = newChunk(new ChunkPos(cx + dx, cz + dz));
                chunks.put(c.getPos().pack(), c);
            }
        terrain(gen, rs, sm, chunks.values());
        if (FORCED_BIOME != null) {
            Holder<Biome> everywhere = biomeList.stream().filter(b -> name(b).equals(FORCED_BIOME)).findFirst().orElseThrow();
            for (ProtoChunk c : chunks.values()) {
                c.fillBiomes((x, y, z) -> everywhere);
                c.fillNoiseBiomesFromNoise(factory, (x, y, z) -> everywhere);
            }
        }
        Random drawn = new Random(0);
        if (!LITTER.isEmpty()) for (ProtoChunk c : chunks.values()) {
            for (BlockPos p : BlockPos.betweenClosed(c.getPos().getMinBlockX(), -60, c.getPos().getMinBlockZ(), c.getPos().getMaxBlockX(), -21, c.getPos().getMaxBlockZ()))
                if (drawn.nextInt(3) == 0) c.setBlockState(p, LITTER.get(drawn.nextInt(LITTER.size())), 0);
        }
        String stem = (FORCE != null ? (NETHER ? "nforce_" : "force_") + FORCE + "_" : NETHER ? "nether_" : END ? "end_" : "decor_") + seed + "_" + cx + "_" + cz;
        try (DataOutputStream o = new DataOutputStream(new BufferedOutputStream(Files.newOutputStream(out.resolve(stem + ".bin"))))) {
            o.writeBytes("DEC3");
            o.writeInt(MIN_Y);
            o.writeInt(HEIGHT);
            o.writeInt(SEA);
            o.writeInt(gen.getMinY());
            o.writeInt(gen.getGenDepth());
            o.writeLong(seed);
            o.writeInt(cx);
            o.writeInt(cz);
            o.writeInt(biomeList.size());
            for (Holder<Biome> b : biomeList) o.writeUTF(name(b));
            for (ProtoChunk c : chunks.values()) {
                writeBlocks(o, c);
                writeHeights(o, c, WG);
                writeHeights(o, c, FINAL);
                writeBiomes(o, c);
            }
            // The central chunk alone, with what each feature changes.
            int[][][] snap = {snapshot(region)};
            String[] cur = {null};
            List<String> trace = new ArrayList<>();
            Runnable flush = () -> {
                int[][] now = snapshot(region);
                List<String> changes = new ArrayList<>();
                int k = 0;
                for (int dz = -1; dz <= 1; dz++)
                    for (int dx = -1; dx <= 1; dx++) {
                        int[] a = snap[0][k], b = now[k];
                        for (int i = 0; i < SIZE; i++)
                            if (a[i] != b[i]) {
                                int x = (cx + dx) * 16 + (i & 15), z = (cz + dz) * 16 + ((i >> 4) & 15), y = MIN_Y + (i >> 8);
                                changes.add(x + " " + y + " " + z + " " + b[i]);
                            }
                        k++;
                    }
                if (cur[0] != null || !changes.isEmpty()) {
                    trace.add("F " + shortName(cur[0]) + " " + changes.size());
                    trace.addAll(changes);
                }
                snap[0] = now;
            };
            region.onFeature = nm -> { flush.run(); cur[0] = nm; };
            long t0 = System.nanoTime();
            if (FORCE != null) forcePlace(gen, region, chunks.get(center.pack()));
            else gen.applyBiomeDecoration(region.self, chunks.get(center.pack()), sm);
            long t1 = System.nanoTime();
            region.onFeature = null;
            flush.run();
            for (ProtoChunk c : chunks.values()) {
                writeBlocks(o, c);
                writeHeights(o, c, FINAL);
            }
            Files.write(out.resolve(stem + ".trace"), trace);
            System.out.println(stem + " " + name(chunks.get(center.pack()).getBiome(cx * 16 + 8, 64, cz * 16 + 8)) + " " + (t1 - t0) / 1000 + " us");
        }
    }

    // ---- Chunks decorated in a known order ----
    static void area(Path out, NoiseBasedChunkGenerator gen, BiomeSource src, long seed, int x0, int z0, int x1, int z1) throws Exception {
        RandomState rs = RandomState.createForGenerator(lookup.lookupOrThrow(Registries.NOISE), seed, gen, LevelHeightAccessor.create(MIN_Y, HEIGHT));
        Map<Long, ProtoChunk> chunks = new LinkedHashMap<>();
        Region first = new Region(chunks, new ChunkPos(x0, z0), seed, rs, src);
        StructureManager sm = new StructureManager(first.self, new WorldOptions(seed, false, false), null);
        for (int cz = z0 - 1; cz <= z1 + 1; cz++)
            for (int cx = x0 - 1; cx <= x1 + 1; cx++) {
                ProtoChunk c = newChunk(new ChunkPos(cx, cz));
                chunks.put(c.getPos().pack(), c);
            }
        terrain(gen, rs, sm, chunks.values());
        for (int cz = z0; cz <= z1; cz++)
            for (int cx = x0; cx <= x1; cx++) {
                Region r = new Region(chunks, new ChunkPos(cx, cz), seed, rs, src);
                StructureManager sm2 = new StructureManager(r.self, new WorldOptions(seed, false, false), null);
                gen.applyBiomeDecoration(r.self, chunks.get(ChunkPos.pack(cx, cz)), sm2);
            }
        String stem = (NETHER ? "narea_" : END ? "earea_" : "area_") + seed + "_" + x0 + "_" + z0 + "_" + x1 + "_" + z1;
        try (DataOutputStream o = new DataOutputStream(new BufferedOutputStream(Files.newOutputStream(out.resolve(stem + ".bin"))))) {
            o.writeBytes("ARE1");
            o.writeLong(seed);
            o.writeInt(x0);
            o.writeInt(z0);
            o.writeInt(x1);
            o.writeInt(z1);
            for (ProtoChunk c : chunks.values()) writeBlocks(o, c);
        }
        System.out.println(stem);
    }

    /** The rings of the seed, then what each chunk of the square [-radius, radius[ and of the first ring starts,
     *  as it is saved: `structures_<dimension>_<seed>.nbt`. */
    static void structures(Path out, NoiseBasedChunkGenerator gen, net.minecraft.server.packs.resources.ResourceManager files, long seed, int radius) throws Exception {
        RandomState rs = RandomState.createForTesting(lookup.lookupOrThrow(Registries.NOISE), seed, gen.generatorSettings().value());
        ChunkGeneratorStructureState state = gen.createState(lookup.lookupOrThrow(Registries.STRUCTURE_SET), rs, seed);
        var saves = net.minecraft.world.level.storage.LevelStorageSource.createDefault(Files.createTempDirectory(Path.of("").toAbsolutePath(), "saves"));
        var level = END ? Level.END : NETHER ? Level.NETHER : Level.OVERWORLD;
        LevelHeightAccessor height = LevelHeightAccessor.create(MIN_Y, HEIGHT);
        var root = new net.minecraft.nbt.CompoundTag();
        var list = new net.minecraft.nbt.ListTag();
        try (var save = saves.createAccess("none")) {
            var templates = new net.minecraft.world.level.levelgen.structure.templatesystem.StructureTemplateManager(files, save, net.minecraft.util.datafix.DataFixers.getDataFixer(), net.minecraft.core.registries.BuiltInRegistries.BLOCK);
            RegistryAccess all = new RegistryAccess.ImmutableRegistryAccess(java.util.stream.Stream.concat(
                RegistryAccess.fromRegistryOfRegistries(net.minecraft.core.registries.BuiltInRegistries.REGISTRY).registries(), WORLD.registries()));
            var context = new net.minecraft.world.level.levelgen.structure.pieces.StructurePieceSerializationContext(all, templates);
            Set<ChunkPos> chunks = new LinkedHashSet<>();
            for (int x = -radius; x < radius; x++) for (int z = -radius; z < radius; z++) chunks.add(new ChunkPos(x, z));
            for (var set : state.possibleStructureSets()) {
                if (!(set.value().placement() instanceof net.minecraft.world.level.levelgen.structure.placement.ConcentricRingsStructurePlacement rings)) continue;
                List<ChunkPos> at = state.getRingPositionsFor(rings);
                root.putIntArray("rings", at.stream().flatMapToInt(p -> java.util.stream.IntStream.of(p.x(), p.z())).toArray());
                chunks.addAll(at.subList(0, 3));
            }
            for (ChunkPos at : chunks) {
                var starts = new net.minecraft.nbt.CompoundTag();
                var sampler = rs.createClimateSampler(net.minecraft.world.level.levelgen.densityfunction.SamplerContext.builder().enableCaches().build());
                for (var set : state.possibleStructureSets()) {
                    if (!set.value().placement().isStructureChunk(state, at.x(), at.z())) continue;
                    var start = set.value().tryGenerateStartInChunk(gen, all, state, at, height, templates, level, sampler);
                    if (start != null) starts.put(lookup.lookupOrThrow(Registries.STRUCTURE).listElements().filter(e -> e.value() == start.getStructure()).findFirst().orElseThrow().key().identifier().toString(), start.createTag(context, at));
                }
                if (starts.isEmpty()) continue;
                starts.putIntArray("at", new int[]{at.x(), at.z()});
                list.add(starts);
            }
        }
        root.put("chunks", list);
        try (DataOutputStream w = new DataOutputStream(new BufferedOutputStream(Files.newOutputStream(out.resolve("structures_" + (END ? "end" : NETHER ? "nether" : "overworld") + "_" + seed + ".nbt"))))) {
            net.minecraft.nbt.NbtIo.write(root, w);
        }
    }

    public static void main(String[] args) throws Exception {
        Path out = Paths.get(args[0]);
        Files.createDirectories(out);
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var rm = new net.minecraft.server.packs.resources.MultiPackResourceManager(net.minecraft.server.packs.PackType.SERVER_DATA, List.of(net.minecraft.server.packs.repository.ServerPacksSource.createVanillaPackSource().fullResources()));
        // The registries of the generation as a server reads them: from the data, not from the code.
        RegistryAccess.Frozen staticAccess = RegistryAccess.fromRegistryOfRegistries(net.minecraft.core.registries.BuiltInRegistries.REGISTRY);
        List<Registry.PendingTags<?>> staticTags = net.minecraft.tags.TagLoader.loadTagsForExistingRegistries(rm, staticAccess);
        List<HolderLookup.RegistryLookup<?>> ctxRegs = net.minecraft.tags.TagLoader.buildUpdatedLookups(staticAccess, staticTags);
        RegistryAccess.Frozen world = net.minecraft.resources.RegistryDataLoader.load(rm, ctxRegs, net.minecraft.resources.RegistryDataLoader.WORLD_REGISTRIES, Runnable::run).join();
        for (var pt : staticTags) pt.apply();
        lookup = world;
        WORLD = world;
        HolderLookup.RegistryLookup<Biome> biomes = lookup.lookupOrThrow(Registries.BIOME);
        IdMapper<Holder<Biome>> ids = new IdMapper<>();
        biomes.listElements().sorted(Comparator.comparing(e -> e.key().identifier().toString())).forEach(e -> {
            biomeIndex.put(e, biomeList.size());
            biomeList.add(e);
            ids.add(e);
        });
        Strategy<BlockState> bs = Strategy.createForBlockStates(Block.BLOCK_STATE_REGISTRY);
        factory = new PalettedContainerFactory(bs, Blocks.AIR.defaultBlockState(), null, biomes.getOrThrow(Biomes.PLAINS), Strategy.createForNoiseBiomes(ids), null, Strategy.createForBiomes(ids), null);
        overworldType = lookup.lookupOrThrow(Registries.DIMENSION_TYPE).getOrThrow(END ? BuiltinDimensionTypes.END : NETHER ? BuiltinDimensionTypes.NETHER : BuiltinDimensionTypes.OVERWORLD).value();
        MappedRegistry<Structure> structures = new MappedRegistry<>(Registries.STRUCTURE, Lifecycle.stable());
        structures.freeze();
        MappedRegistry<PlacedFeature> placed = new MappedRegistry<>(Registries.PLACED_FEATURE, Lifecycle.stable());
        lookup.lookupOrThrow(Registries.PLACED_FEATURE).listElements().forEach(e -> placed.register(e.key(), e.value(), RegistrationInfo.BUILT_IN));
        placed.freeze();
        access = WORLD;
        BiomeSource src = END ? net.minecraft.world.level.biome.TheEndBiomeSource.create(biomes) : MultiNoiseBiomeSource.createFromList(new MultiNoiseBiomeSourceParameterList((NETHER ? MultiNoiseBiomeSourceParameterList.Preset.NETHER : MultiNoiseBiomeSourceParameterList.Preset.OVERWORLD), biomes).parameters());
        NoiseBasedChunkGenerator gen = new NoiseBasedChunkGenerator(src, lookup.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(END ? NoiseGeneratorSettings.END : NETHER ? NoiseGeneratorSettings.NETHER : NoiseGeneratorSettings.OVERWORLD));
        FAKE_LEVEL = fakeLevel(gen);
        List<long[]> cases = new ArrayList<>();
        int first = 1;
        if (args.length > 1 && args[1].startsWith("area:")) {
            String[] p = args[1].split(":");
            area(out, gen, src, Long.parseLong(p[1]), Integer.parseInt(p[2]), Integer.parseInt(p[3]), Integer.parseInt(p[4]), Integer.parseInt(p[5]));
            System.out.println("ok");
            return;
        }
        if (args.length > 1 && args[1].startsWith("structures:")) {
            String[] p = args[1].split(":");
            structures(out, gen, rm, Long.parseLong(p[1]), Integer.parseInt(p[2]));
            System.out.println("ok");
            return;
        }
        if (args.length > 1 && args[1].startsWith("force:")) { String[] p = args[1].split(":"); FORCE = p[2]; TRIES.put(p[1] + ":" + p[2], Integer.parseInt(p[3])); first = 2; }
        if (args.length > 1 && args[1].startsWith("mix:")) {
            String[] p = args[1].split(":");
            FORCE = p[1];
            FORCED_BIOME = "minecraft:" + p[2];
            for (String each : p[3].split(",")) TRIES.put("minecraft:" + each.split("=")[0], Integer.parseInt(each.split("=")[1]));
            if (p.length > 4) for (String name : p[4].split(",")) {
                // As many of each block, whatever its states.
                List<BlockState> states = net.minecraft.core.registries.BuiltInRegistries.BLOCK.getValue(Identifier.parse(name)).getStateDefinition().getPossibleStates();
                for (int i = 0; i < 12; i++) LITTER.add(states.get(i * 7 % states.size()));
            }
            first = 2;
        }
        for (int i = first; i < args.length; i++) {
            String[] p = args[i].split(":");
            cases.add(new long[]{Long.parseLong(p[0]), Long.parseLong(p[1]), Long.parseLong(p[2])});
        }
        for (long[] c : cases) decorate(out, gen, src, c[0], (int) c[1], (int) c[2]);
        System.out.println("ok");
    }
}

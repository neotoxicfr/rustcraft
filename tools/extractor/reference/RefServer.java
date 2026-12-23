import com.mojang.authlib.GameProfile;
import com.mojang.authlib.services.ServicesKeySet;
import com.mojang.brigadier.ParseResults;
import com.mojang.brigadier.exceptions.CommandSyntaxException;
import com.mojang.serialization.Dynamic;
import io.netty.buffer.ByteBuf;
import io.netty.buffer.Unpooled;
import io.netty.channel.Channel;
import io.netty.channel.ChannelHandler;
import io.netty.channel.ChannelInitializer;
import io.netty.channel.embedded.EmbeddedChannel;
import it.unimi.dsi.fastutil.ints.Int2ObjectMap;
import java.io.BufferedReader;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.PrintStream;
import java.io.PrintWriter;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.net.InetAddress;
import java.net.Proxy;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.Comparator;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Queue;
import java.util.StringJoiner;
import java.util.UUID;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;
import java.util.stream.Stream;
import net.minecraft.SharedConstants;
import net.minecraft.SystemReport;
import net.minecraft.commands.CommandSourceStack;
import net.minecraft.commands.Commands;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Registry;
import net.minecraft.core.UUIDUtil;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.network.Connection;
import net.minecraft.network.protocol.PacketFlow;
import net.minecraft.network.protocol.game.ServerboundAcceptTeleportationPacket;
import net.minecraft.network.protocol.game.ServerboundPlayerLoadedPacket;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.Services;
import net.minecraft.server.WorldLoader;
import net.minecraft.server.WorldStem;
import net.minecraft.server.level.ChunkHolder;
import net.minecraft.server.level.ChunkMap;
import net.minecraft.server.level.ServerEntity;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.server.level.ServerPlayer;
import net.minecraft.server.level.progress.LoggingLevelLoadListener;
import net.minecraft.server.network.CommonListenerCookie;
import net.minecraft.server.network.ServerConnectionListener;
import net.minecraft.server.network.ServerGamePacketListenerImpl;
import net.minecraft.server.network.ServerHandshakePacketListenerImpl;
import net.minecraft.server.notifications.EmptyNotificationService;
import net.minecraft.server.notifications.NotificationManager;
import net.minecraft.server.packs.repository.PackRepository;
import net.minecraft.server.packs.repository.ServerPacksSource;
import net.minecraft.server.permissions.LevelBasedPermissionSet;
import net.minecraft.server.permissions.PermissionSet;
import net.minecraft.server.players.NameAndId;
import net.minecraft.server.players.PlayerList;
import net.minecraft.server.players.ProfileResolver;
import net.minecraft.server.players.UserNameToIdResolver;
import net.minecraft.util.RandomSource;
import net.minecraft.util.Util;
import net.minecraft.util.datafix.DataFixers;
import net.minecraft.util.debugchart.LocalSampleLogger;
import net.minecraft.util.debugchart.SampleLogger;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.GameType;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.LevelSettings;
import net.minecraft.world.level.WorldDataConfiguration;
import net.minecraft.world.level.WorldGenLevel;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.properties.Property;
import net.minecraft.world.level.chunk.ChunkAccess;
import net.minecraft.world.level.chunk.LevelChunk;
import net.minecraft.world.level.chunk.status.ChunkStatus;
import net.minecraft.world.level.dimension.LevelStem;
import net.minecraft.world.level.levelgen.PositionalRandomFactory;
import net.minecraft.world.level.levelgen.WorldDimensions;
import net.minecraft.world.level.levelgen.WorldGenSettings;
import net.minecraft.world.level.levelgen.WorldOptions;
import net.minecraft.world.level.storage.LevelDataAndDimensions;
import net.minecraft.world.level.storage.LevelStorageSource;
import net.minecraft.world.level.storage.PrimaryLevelData;

/**
 * Reference server (development tool, never run by Rustcraft): the installed official game's own
 * world code, started like the game's automated tests do, without window, dedicated-server launcher,
 * licence prompt or account. Run it through {@code tools/compare/reference.py}, which describes the
 * commands and the scene format.
 *
 * <pre>
 *   scene &lt;world&gt; [keep]     plays the scenes listed on the standard input, one a line, separated by
 *                            tabs: record, folder of the world's copy, scripts to play one after another
 *   gen   &lt;world&gt; &lt;seed&gt; &lt;preset&gt; &lt;structures&gt; &lt;dimension&gt; &lt;cx0&gt; &lt;cz0&gt; &lt;cx1&gt; &lt;cz1&gt;
 *   serve &lt;world&gt; &lt;port&gt; &lt;seconds&gt;
 * </pre>
 *
 * Needs the {@code FixedSeeds} agent, without which two runs differ.
 */
public class RefServer extends MinecraftServer {
    /** The simulated player; the offline UUID comes from the name. */
    private static final String PLAYER = "AgentS6";
    /** View and simulation distances, in chunks: the game's own first settings. */
    private static final int DISTANCE = 12;
    /** Nanoseconds. */
    private static final long TICK = 50_000_000L;
    /** First seed handed out in each world opened. */
    private static final long SEED = 42;

    /** What a run does once the world is open. */
    private interface Job {
        void run(RefServer server) throws Exception;
    }

    /** A world to create instead of reading its settings. */
    private record NewWorld(long seed, String preset, boolean structures) {}

    // The game's log also goes to the standard output: ours is marked.
    private static final PrintStream REPORT = System.out;

    private static void report(String kind, Object... what) {
        StringJoiner line = new StringJoiner("\t", "[ref]\t" + kind + "\t", "");
        for (Object w : what) line.add(String.valueOf(w).replaceAll("\\s+", " "));
        REPORT.println(line);
        REPORT.flush();
    }

    private static String since(long start) {
        return String.format("%.2f", (System.nanoTime() - start) / 1e9);
    }

    public static void main(String[] args) {
        boolean ok = false;
        try {
            ok = run(args);
        } catch (Throwable e) {
            report("error", e);
            e.printStackTrace();
        }
        // The game's own threads would keep the program alive.
        System.exit(ok ? 0 : 1);
    }

    private static boolean run(String[] args) throws Exception {
        long start = System.nanoTime();
        // One thread does everything, under the name the game gives it. Only the server open to players
        // keeps the game's others, its clock and the date.
        Thread.currentThread().setName("Server thread");
        FixedSeeds.realDate = args[0].equals("serve");
        FixedSeeds.runner = FixedSeeds.realDate ? null : Thread.currentThread();
        FixedSeeds.reset(SEED);
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        // Its static generator would take a seed in the first scene which has one, and only there.
        Class.forName("net.minecraft.world.level.block.entity.EnchantingTableBlockEntity");
        report("started", since(start));
        Path world = Path.of(args[1]).toAbsolutePath();
        return switch (args[0]) {
            case "scene" -> scenes(world, args.length > 2);
            case "gen" -> open(world, new NewWorld(Long.parseLong(args[2]), args[3], Boolean.parseBoolean(args[4])), true,
                server -> server.generate(world, args[5], Arrays.stream(args, 6, 10).mapToInt(Integer::parseInt).toArray()));
            case "serve" -> open(world, null, true, server -> server.serve(Integer.parseInt(args[2]), Long.parseLong(args[3])));
            default -> throw new IllegalArgumentException(args[0]);
        };
    }

    /** Each scene in its own copy of the world and its own server: nothing passes from one to the next. */
    private static boolean scenes(Path world, boolean keep) throws Exception {
        boolean ok = true;
        BufferedReader list = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
        for (String line; (line = list.readLine()) != null; ) {
            String[] w = line.split("\t");
            long start = System.nanoTime();
            Path record = Path.of(w[0]), copy = Path.of(w[1]);
            copyWorld(world, copy);
            int[] ticks = {0};
            boolean played = open(copy, null, keep, server -> {
                try (PrintWriter out = new PrintWriter(Files.newBufferedWriter(record, StandardCharsets.UTF_8));
                     Scene scene = new Scene(server, out)) {
                    for (int i = 2; i < w.length; i++) scene.play(Path.of(w[i]));
                    // An empty record would pass for a scene in which nothing changes.
                    if (scene.level == null && !keep) throw new IllegalArgumentException("records nothing: no `region`");
                    ticks[0] = scene.tick;
                    if (out.checkError()) throw new IOException("cannot write " + record);
                }
            });
            if (!keep) delete(copy);
            report("scene", w[0], played ? "ok" : "failed", ticks[0], since(start));
            ok &= played;
        }
        return ok;
    }

    private static void copyWorld(Path from, Path to) throws IOException {
        if (Files.exists(to)) throw new IOException(to + " exists already");
        try (Stream<Path> files = Files.walk(from)) {
            for (Path f : (Iterable<Path>) files::iterator)
                if (!f.getFileName().toString().equals("session.lock")) Files.copy(f, to.resolve(from.relativize(f).toString()));
        }
    }

    private static void delete(Path folder) throws IOException {
        try (Stream<Path> files = Files.walk(folder)) {
            for (Path f : (Iterable<Path>) files.sorted(Comparator.reverseOrder())::iterator) Files.delete(f);
        }
    }

    /** Opens a world, runs the job and closes the world. False if something failed. */
    private static boolean open(Path world, NewWorld create, boolean save, Job job) throws Exception {
        FixedSeeds.reset(SEED);
        nextEntity(1);
        LevelStorageSource source = LevelStorageSource.createDefault(world.getParent());
        LevelStorageSource.LevelStorageAccess access = source.createAccess(world.getFileName().toString());
        if (create == null && !access.hasWorldData()) throw new IOException("no world in " + world);
        PackRepository packs = ServerPacksSource.createPackRepository(access);
        Dynamic<?> saved = create == null ? access.getUnfixedDataTagWithFallback() : null;
        WorldDataConfiguration config = saved == null ? WorldDataConfiguration.DEFAULT : LevelStorageSource.readDataConfig(saved);
        var init = new WorldLoader.InitConfig(new WorldLoader.PackConfig(packs, config, false, saved == null),
            Commands.CommandSelection.INTEGRATED, LevelBasedPermissionSet.GAMEMASTER);
        Queue<Runnable> tasks = new ArrayDeque<>();
        CompletableFuture<WorldStem> loading = WorldLoader.load(init, context -> {
            Registry<LevelStem> stems = context.datapackDimensions().lookupOrThrow(Registries.LEVEL_STEM);
            if (saved != null) {
                LevelDataAndDimensions d = LevelStorageSource.getLevelDataAndDimensions(
                    access, saved, context.dataConfiguration(), stems, context.datapackWorldRegistries());
                return new WorldLoader.DataLoadOutput<>(d.worldDataAndGenSettings(), d.dimensions().dimensionsRegistryAccess());
            }
            WorldDimensions dimensions = context.datapackWorldRegistries().lookupOrThrow(Registries.WORLD_PRESET)
                .getOrThrow(ResourceKey.create(Registries.WORLD_PRESET, Identifier.parse(create.preset)))
                .value().createWorldDimensions();
            WorldDimensions.Complete baked = dimensions.bake(stems);
            LevelSettings settings = new LevelSettings("reference", GameType.CREATIVE,
                LevelSettings.DifficultySettings.DEFAULT, true, context.dataConfiguration());
            var data = new PrimaryLevelData(settings, baked.specialWorldProperty(), baked.lifecycle());
            var generation = new WorldGenSettings(new WorldOptions(create.seed, create.structures, false), dimensions);
            return new WorldLoader.DataLoadOutput<>(
                new LevelDataAndDimensions.WorldDataAndGenSettings(data, generation), baked.dimensionsRegistryAccess());
        }, WorldStem::new, Util.backgroundExecutor(), tasks::add);
        while (!loading.isDone()) {
            Runnable task = tasks.poll();
            if (task != null) task.run();
            else if (!FixedSeeds.runTask()) Thread.sleep(1);
        }
        RefServer server = new RefServer(Thread.currentThread(), access, packs, loading.join(), save, job);
        server.runServer();
        // Of no more use, but not to be left to the next world.
        while (FixedSeeds.runTask()) {}
        return !server.failed;
    }

    private final boolean save;
    private final Job job;
    private boolean failed;
    /** Open to guests: from the first of them on. */
    private boolean published;
    /** True while the game computes: what is thrown then comes from the game, not from the scene. */
    private boolean computing;

    private RefServer(Thread thread, LevelStorageSource.LevelStorageAccess access, PackRepository packs, WorldStem stem, boolean save, Job job) {
        super(thread, access, packs, stem, Optional.empty(), Proxy.NO_PROXY, DataFixers.getDataFixer(),
            new Services(null, ServicesKeySet.EMPTY, null, new Names(), new Profiles()),
            LoggingLevelLoadListener.forDedicatedServer(), false, new NotificationManager());
        this.save = save;
        this.job = job;
        FixedSeeds.serverTask = this::pollServerTask;
    }

    @Override
    protected boolean initServer() {
        setPlayerList(new PlayerList(this, registries(), playerDataStorage, new EmptyNotificationService()) {});
        getPlayerList().setViewDistance(DISTANCE);
        getPlayerList().setSimulationDistance(DISTANCE);
        loadLevel();
        return true;
    }

    /** The game's loop replaced by the job. */
    @Override
    protected void runServer() {
        try {
            initServer();
            job.run(this);
        } catch (Throwable e) {
            failed = true;
            report("error", e);
            e.printStackTrace();
            // The game stops there too; closing would wait for ever for the chunk in progress.
            if (computing) System.exit(1);
        }
        Util.setTimeSource(System::nanoTime);
        try {
            if (!save) forgetChanges();
            stopServer();
        } catch (Throwable e) {
            failed = true;
            report("error", e);
            e.printStackTrace();
        }
    }

    /** Compressing the chunks of a copy about to be thrown away was the longest part of a short scene. */
    private void forgetChanges() throws IllegalAccessException {
        for (ServerLevel level : getAllLevels())
            for (Object holder : ((Map<?, ?>) CHUNKS.get(level.getChunkSource().chunkMap)).values()) {
                ChunkAccess chunk = ((ChunkHolder) holder).getLatestChunk();
                if (chunk != null) chunk.tryMarkSaved();
            }
    }

    private static final Field CHUNKS = field(ChunkMap.class, "visibleChunkMap");

    // ---- gen ----

    private static final List<String> DECORATED = Collections.synchronizedList(new ArrayList<>());

    /** Called by the game (rewritten by the agent) when it starts to decorate a chunk. */
    public static void decorated(WorldGenLevel level, ChunkAccess chunk) {
        DECORATED.add(level.getLevel().dimension().identifier() + " " + chunk.getPos().x() + " " + chunk.getPos().z());
    }

    private void generate(Path world, String dimension, int[] box) throws IOException {
        ServerLevel level = getLevel(ResourceKey.create(Registries.DIMENSION, Identifier.parse(dimension)));
        if (level == null) throw new IllegalArgumentException("no dimension " + dimension);
        int n = 0;
        computing = true;
        for (int z = box[1]; z <= box[3]; z++)
            for (int x = box[0]; x <= box[2]; x++, n++) level.getChunkSource().getChunk(x, z, ChunkStatus.FULL, true);
        // What the chunks have started (light, neighbours) ends before the save.
        finishTasks();
        computing = false;
        Files.write(world.resolveSibling(world.getFileName() + ".order"), DECORATED);
        report("generated", n);
    }

    // ---- serve ----

    /** The game's own rhythm, 20 ticks a second, on this machine's loopback address only. */
    private void serve(int port, long seconds) throws Exception {
        setUsesAuthentication(false);
        getConnection().startTcpServerListener(InetAddress.getLoopbackAddress(), port);
        report("listening", port);
        long next = Util.getNanos();
        for (long end = next + seconds * 1_000_000_000L; next < end; ) {
            next += TICK;
            tickUntil(next);
            waitUntilNextTick();
        }
    }

    // ---- ticks ----

    private static Field field(Class<?> owner, String name) {
        try {
            Field f = owner.getDeclaredField(name);
            f.setAccessible(true);
            return f;
        } catch (NoSuchFieldException e) {
            throw new IllegalStateException(e);
        }
    }

    private static void nextEntity(int number) throws IllegalAccessException {
        ((AtomicInteger) field(ServerLevel.class, "ENTITY_COUNTER").get(null)).set(number - 1);
    }

    private static final Field DEADLINE = field(MinecraftServer.class, "nextTickTimeNanos");
    private static final Field LATE_DEADLINE = field(MinecraftServer.class, "delayedTasksMaxNextTickTimeNanos");

    /** One tick of the game, whose next one is due at `deadline`: before it, the game "has time" and
     * does the work it otherwise puts off (chunks to unload, to save...). */
    private void tickUntil(long deadline) throws IllegalAccessException {
        DEADLINE.setLong(this, deadline);
        LATE_DEADLINE.setLong(this, deadline);
        processPacketsAndTick(false);
    }

    /** Until nothing is left to do: what a tick has started is over before the next one, whatever the
     * load of the machine. */
    private void finishTasks() {
        while (pollServerTask() || FixedSeeds.runTask()) {}
    }

    private boolean pollServerTask() {
        boolean done = pollTask();
        for (ServerLevel level : getAllLevels()) done |= level.getChunkSource().pollTask();
        return done;
    }

    /** One tick on the scene's clock, which stands still during the tick; the packets of the guests come first. */
    private void step(List<Guest> guests) throws Exception {
        FixedSeeds.elapsed += TICK;
        for (Guest guest : guests) guest.act();
        computing = true;
        tickUntil(FixedSeeds.elapsed + TICK);
        finishTasks();
        computing = false;
    }

    private static final Field TICKS = field(MinecraftServer.class, "tickCount");
    private static final Field LATENCIES = field(PlayerList.class, "sendAllPlayerInfoIn");
    private static final Field SESSION = field(ServerConnectionListener.class, "sessionId");
    private static final Field STATUS = field(MinecraftServer.class, "status");
    private static final Field TRACKED = field(ChunkMap.class, "entityMap");
    private static final Field TRACKER_TICKS = field(ServerEntity.class, "tickCount");
    private static final Field TRACKER_DELAY = field(ServerEntity.class, "teleportDelay");

    /** The world opens to guests. The two sides of a comparison do not take as many ticks to load their
     * chunks: the clock and what the game counts in ticks go to the next minute, from which they agree. */
    private void publish() throws ReflectiveOperationException {
        published = true;
        int ticks = (getTickCount() / 1200 + 1) * 1200;
        TICKS.setInt(this, ticks);
        FixedSeeds.elapsed = ticks * TICK;
        LATENCIES.setInt(getPlayerList(), 0);
        for (ServerPlayer player : getPlayerList().getPlayers()) {
            Object tracked = ((Int2ObjectMap<?>) TRACKED.get(player.level().getChunkSource().chunkMap)).get(player.getId());
            Object tracker = field(tracked.getClass(), "serverEntity").get(tracked);
            TRACKER_TICKS.setInt(tracker, 0);
            TRACKER_DELAY.setInt(tracker, 0);
        }
        // Drawn at each start by the game; the same for all its connections.
        SESSION.set(getConnection(), new UUID(0, 0));
        // What a player's own server says of itself: the loop which makes it does not run here.
        setMotd(PLAYER + " - " + getWorldData().getLevelName());
        Method status = MinecraftServer.class.getDeclaredMethod("buildServerStatus");
        status.setAccessible(true);
        STATUS.set(this, status.invoke(this));
    }

    // ---- answers the game asks of every server ----

    private final LocalSampleLogger samples = new LocalSampleLogger(4);
    @Override protected SampleLogger getTickTimeLogger() { return samples; }
    @Override public boolean isTickTimeLoggingEnabled() { return false; }
    @Override public SystemReport fillServerSystemReport(SystemReport r) { return r; }
    @Override public LevelBasedPermissionSet operatorUserPermissions() { return LevelBasedPermissionSet.ALL; }
    @Override public PermissionSet getFunctionCompilationPermissions() { return LevelBasedPermissionSet.GAMEMASTER; }
    @Override public boolean shouldRconBroadcast() { return false; }
    @Override public boolean isDedicatedServer() { return false; }
    @Override public int getRateLimitPacketsPerSecond() { return 0; }
    @Override public int getCommandSpamThresholdSeconds() { return 0; }
    @Override public int getChatSpamThresholdSeconds() { return 0; }
    @Override public boolean useNativeTransport() { return false; }
    @Override public boolean isPublished() { return published; }
    @Override public int getMaxPlayers() { return 8; }
    @Override public boolean shouldInformAdmins() { return false; }
    /** The others are guests, as on a world open to the local network. */
    @Override public boolean isSingleplayerOwner(NameAndId who) { return who.name().equals(PLAYER); }

    /** Offline names only: nothing is ever asked of the account services. */
    private static class Names implements UserNameToIdResolver {
        @Override public void add(NameAndId id) {}
        @Override public Optional<NameAndId> get(String name) { return Optional.of(NameAndId.createOffline(name)); }
        @Override public Optional<NameAndId> get(UUID id) { return Optional.empty(); }
        @Override public void resolveOfflineUsers(boolean v) {}
        @Override public void save() {}
    }

    private static class Profiles implements ProfileResolver {
        @Override public Optional<GameProfile> fetchByName(String name) { return Optional.empty(); }
        @Override public Optional<GameProfile> fetchById(UUID id) { return Optional.empty(); }
    }

    // ---- scenes ----

    /** A script played by one simulated player; writes what changed after each recorded tick. */
    private static class Scene implements AutoCloseable {
        final RefServer server;
        final PrintWriter out;
        /** Its `player` changes when the player comes back to life. */
        final ServerGamePacketListenerImpl client;
        final EmbeddedChannel channel;
        int tick;
        /** The last `random`, 3 when none is imposed. */
        int imposed = 3;

        /** Level and box recorded. */
        ServerLevel level;
        BlockPos low, high;
        BlockState[] last;

        /** In the order in which they came. */
        final List<Guest> guests = new ArrayList<>();

        Scene(RefServer server, PrintWriter out) {
            this.server = server;
            this.out = out;
            Util.setTimeSource(() -> FixedSeeds.elapsed);
            GameProfile who = new GameProfile(UUIDUtil.createOfflinePlayerUUID(PLAYER), PLAYER);
            CommonListenerCookie cookie = CommonListenerCookie.createInitial(who, false);
            var player = new ServerPlayer(server, server.overworld(), who, cookie.clientInformation());
            Connection connection = new Connection(PacketFlow.SERVERBOUND);
            channel = new EmbeddedChannel(new ChannelHandler[]{connection});
            server.getPlayerList().placeNewPlayer(connection, player, cookie);
            client = player.connection;
            // The player's own tick (items picked up, hunger, effects, statistics...) is run by its
            // connection, after the levels: the listener adds it itself to those which come from outside.
            server.getConnection().getConnections().add(connection);
        }

        void play(Path script) throws Exception {
            List<String> lines = Files.readAllLines(script, StandardCharsets.UTF_8);
            for (int i = 0; i < lines.size(); i++) {
                String line = lines.get(i).trim();
                if (line.isEmpty() || line.startsWith("#")) continue;
                try {
                    play(line);
                } catch (Exception e) {
                    throw new IllegalArgumentException(script.getFileName() + ", line " + (i + 1) + ", " + line + ": " + e, e);
                }
            }
        }

        private void play(String line) throws Exception {
            String word = line.split("\\s+", 2)[0];
            switch (word) {
                case "region" -> {
                    int[] n = numbers(line, 6);
                    level = client.player.level();
                    BlockPos a = new BlockPos(n[0], n[1], n[2]), b = new BlockPos(n[3], n[4], n[5]);
                    low = BlockPos.min(a, b);
                    BlockPos size = BlockPos.max(a, b).subtract(low).offset(1, 1, 1);
                    last = new BlockState[Math.multiplyExact(Math.multiplyExact(size.getX(), size.getY()), size.getZ())];
                    high = low.offset(size).offset(-1, -1, -1);
                    record();
                }
                case "distance" -> {
                    int n = numbers(line, 1)[0];
                    server.getPlayerList().setViewDistance(n);
                    server.getPlayerList().setSimulationDistance(n);
                }
                case "load" -> load(numbers(line, 4));
                case "seed" -> FixedSeeds.restart(numbers(line, 1)[0]);
                case "nextid" -> nextEntity(numbers(line, 1)[0]);
                case "random" -> {
                    int value = List.of("min", "mid", "max", "drawn").indexOf(line.substring(word.length()).trim());
                    if (value < 0) throw new IllegalArgumentException("min, mid, max or drawn expected");
                    imposed = value;
                    for (ServerLevel l : server.getAllLevels()) impose(LEVEL_RANDOM, l, value);
                    impose(PLAYER_RANDOM, client.player, value);
                }
                case "settle" -> {
                    for (int i = numbers(line, 1)[0]; i > 0; i--) step();
                }
                case "guest" -> guest(line.split("\\s+", 3));
                case "tick", "wait" -> {
                    for (int i = numbers(line, 1)[0]; i > 0; i--) {
                        tick++;
                        step();
                        record();
                    }
                }
                default -> {
                    // `/tick freeze` is the game's, `tick 5` ours.
                    if (line.startsWith("/")) line = line.substring(1);
                    CommandSourceStack source = server.createCommandSourceStack();
                    ParseResults<CommandSourceStack> command = server.getCommands().getDispatcher().parse(line, source);
                    // A command which fails is part of the scene; one that the game cannot read is a mistake.
                    CommandSyntaxException mistake = Commands.getParseException(command);
                    if (mistake != null) throw mistake;
                    server.getCommands().performCommand(command, line);
                }
            }
        }

        private static int[] numbers(String line, int count) {
            String[] w = line.split("\\s+");
            if (w.length != count + 1) throw new IllegalArgumentException(count + " numbers expected");
            return Arrays.stream(w, 1, w.length).mapToInt(Integer::parseInt).toArray();
        }

        private static final Field LEVEL_RANDOM = field(Level.class, "random");
        private static final Field PLAYER_RANDOM = field(Entity.class, "random");

        /** Every draw of a level or of the player gives its lowest value (0), the middle (1) or the highest
         * (2), or is drawn again (3), from where the generator had stopped. */
        private static void impose(Field random, Object owner, int value) throws IllegalAccessException {
            RandomSource now = (RandomSource) random.get(owner);
            RandomSource drawn = now instanceof Imposed i ? i.drawn : now;
            random.set(owner, value == 3 ? drawn : new Imposed(drawn, value));
        }

        private void step() throws Exception {
            Imposed.draws = 0;
            // A player come back to life has a new generator.
            impose(PLAYER_RANDOM, client.player, imposed);
            answerAsClient();
            server.step(guests);
            channel.releaseOutbound();
            for (Guest guest : guests) {
                guest.receive();
                guest.lines.toString().lines().forEach(l -> out.printf("%d p %s %s\n", tick, guest.name, l));
                guest.lines.setLength(0);
            }
            guests.removeIf(guest -> !guest.channel.isOpen());
            // An error in the player's tick only shows in the game's log, and the world goes on without it.
            if (!channel.isOpen()) throw new IllegalStateException("the player has left the world (see the game's log)");
        }

        private static final Field AWAITED_POSITION = field(ServerGamePacketListenerImpl.class, "awaitingPositionFromClient");
        private static final Field AWAITED_TELEPORT = field(ServerGamePacketListenerImpl.class, "awaitingTeleport");

        /** What the player's client would answer: the world is shown, the teleport is accepted (without
         * it the server keeps the chunks of the place the player left). */
        private void answerAsClient() throws IllegalAccessException {
            if (!client.hasClientLoaded()) client.handleAcceptPlayerLoad(new ServerboundPlayerLoadedPacket());
            if (AWAITED_POSITION.get(client) == null) return;
            ServerPlayer p = client.player;
            client.handleAcceptTeleportPacket(new ServerboundAcceptTeleportationPacket(
                AWAITED_TELEPORT.getInt(client), p.getX(), p.getY(), p.getZ(), p.getYRot(), p.getXRot()));
        }

        /** Waits, the world standing still, until every chunk of the box ticks its entities; then puts
         * the randomness back to its start, whatever the chunks have drawn. */
        private void load(int[] box) throws Exception {
            var rate = server.tickRateManager();
            boolean frozen = rate.isFrozen();
            rate.setFrozen(true);
            for (int turn = 0; ; turn++) {
                step();
                String missing = missing(box);
                if (missing == null) break;
                // Nothing is left to wait for after a tick: a chunk still missing will never come.
                if (turn == 200) throw new IllegalStateException("chunk " + missing + " does not tick: is the player near it?");
            }
            rate.setFrozen(frozen);
            FixedSeeds.restart(1);
            // By name: the order of the levels is not the same in every world.
            List<ServerLevel> levels = new ArrayList<>();
            server.getAllLevels().forEach(levels::add);
            levels.sort(Comparator.comparing(l -> l.dimension().identifier().toString()));
            for (ServerLevel l : levels) {
                long seed = FixedSeeds.next();
                l.getRandom().setSeed(seed);
                RANDOM_TICKS.setInt(l, (int) seed);
            }
            // The player goes on in a world which stands still; what it does every 20 ticks counts from here.
            client.player.getRandom().setSeed(FixedSeeds.next());
            client.player.tickCount = 0;
        }

        /** `guest NAME WORDS`: a guest comes, does what its client understands or leaves. */
        private void guest(String[] words) throws Exception {
            if (words.length < 3) throw new IllegalArgumentException("guest NAME join, leave or what it does expected");
            Guest there = guests.stream().filter(g -> g.name.equals(words[1])).findAny().orElse(null);
            if (words[2].equals("join")) {
                if (there != null) throw new IllegalArgumentException("already there");
                there = new Guest(server, words[1]);
                guests.add(there);
                there.enter();
            } else if (there == null) {
                throw new IllegalArgumentException("not there");
            } else if (words[2].equals("leave")) {
                there.leave();
            } else {
                there.ask('l', words[2].getBytes(StandardCharsets.UTF_8));
            }
        }

        @Override
        public void close() {
            guests.forEach(Guest::leave);
        }

        /** The positions of the random ticks have their own sequence. */
        private static final Field RANDOM_TICKS = field(Level.class, "randValue");

        private String missing(int[] box) {
            ServerLevel here = client.player.level();
            for (int z = box[1]; z <= box[3]; z++)
                for (int x = box[0]; x <= box[2]; x++)
                    if (!here.isPositionEntityTicking(new BlockPos(x * 16, 0, z * 16)) || !here.areEntitiesLoaded(ChunkPos.pack(x, z)))
                        return x + " " + z;
            return null;
        }

        // ---- record ----

        private void record() {
            if (level == null) return;
            int i = 0;
            for (BlockPos p : BlockPos.betweenClosed(low, high)) {
                // Never `level.getBlockState`, which would bring a missing chunk back.
                LevelChunk chunk = level.getChunkSource().getChunkNow(p.getX() >> 4, p.getZ() >> 4);
                BlockState state = chunk == null ? last[i] : chunk.getBlockState(p);
                if (state != last[i]) {
                    last[i] = state;
                    out.printf("%d b %d %d %d %s\n", tick, p.getX(), p.getY(), p.getZ(), text(state));
                }
                i++;
            }
            List<Entity> all = new ArrayList<>();
            level.getAllEntities().forEach(all::add);
            all.sort(Comparator.comparingInt(Entity::getId));
            for (Entity e : all) {
                if (e instanceof ServerPlayer) continue;
                var pos = e.position();
                var speed = e.getDeltaMovement();
                out.printf("%d e %s id %d pos %s %s %s mot %s %s %s rot %s %s ground %b hp %s rng %s\n", tick,
                    BuiltInRegistries.ENTITY_TYPE.getKey(e.getType()), e.getId(), bits(pos.x), bits(pos.y), bits(pos.z),
                    bits(speed.x), bits(speed.y), bits(speed.z), bits(e.getYRot()), bits(e.getXRot()),
                    e.onGround(), e instanceof LivingEntity l ? bits(l.getHealth()) : "-", generator(e));
            }
        }

        private static final Map<BlockState, String> TEXTS = new HashMap<>();

        private static String text(BlockState state) {
            return TEXTS.computeIfAbsent(state, s -> {
                StringJoiner j = new StringJoiner(",", "[", "]").setEmptyValue("");
                s.getProperties().stream().sorted(Comparator.comparing(Property::getName)).forEach(p -> j.add(value(s, p)));
                return BuiltInRegistries.BLOCK.getKey(s.getBlock()) + j.toString();
            });
        }

        private static <T extends Comparable<T>> String value(BlockState state, Property<T> p) {
            return p.getName() + "=" + p.getName(state.getValue(p));
        }

        private static String bits(double v) {
            return String.format("%016x", Double.doubleToRawLongBits(v));
        }

        private static String bits(float v) {
            return String.format("%08x", Float.floatToRawIntBits(v));
        }

        private static final Map<Class<?>, Field> GENERATORS = new HashMap<>();

        /** State of an entity's own generator: the same after the tick means the same draws during it. */
        private static String generator(Entity e) {
            Object random = e.getRandom();
            try {
                return Long.toHexString(((AtomicLong) GENERATORS.computeIfAbsent(random.getClass(), c -> field(c, "seed")).get(random)).get());
            } catch (IllegalAccessException x) {
                throw new IllegalStateException(x);
            }
        }
    }

    /**
     * A player who comes by the network. The bytes on both ways are those of a real connection; its client
     * is Rustcraft's ({@code crates/rc-client/examples/scripted.rs}, whose requests and answers these are),
     * so that the two sides of a comparison are asked the same things in the same words.
     */
    private static class Guest {
        /** The program of the client. */
        private static final String CLIENT = System.getenv("REFERENCE_GUEST");
        final RefServer server;
        final String name;
        final Process client;
        final Connection connection = new Connection(PacketFlow.SERVERBOUND);
        final EmbeddedChannel channel;
        private final DataOutputStream to;
        private final DataInputStream from;
        /** Lines of its packets not yet in the record. */
        final StringBuilder lines = new StringBuilder();
        /** Bytes of the client kept for the next tick. */
        private byte[] kept;
        private boolean left;

        Guest(RefServer server, String name) throws Exception {
            if (CLIENT == null) throw new IllegalArgumentException("no program for the client of a guest: REFERENCE_GUEST");
            this.server = server;
            this.name = name;
            if (!server.published) server.publish();
            client = new ProcessBuilder(CLIENT, "play", name).redirectError(ProcessBuilder.Redirect.INHERIT).start();
            to = new DataOutputStream(client.getOutputStream());
            from = new DataInputStream(client.getInputStream());
            channel = new EmbeddedChannel(new ChannelInitializer<Channel>() {
                @Override
                protected void initChannel(Channel channel) {
                    Connection.configureSerialization(channel.pipeline(), PacketFlow.SERVERBOUND, false, null);
                    connection.configurePacketHandler(channel.pipeline());
                    connection.setListenerForServerboundHandshake(new ServerHandshakePacketListenerImpl(server, connection));
                }
            });
        }

        /** The login and the configuration, the world standing still; the client's last answer, upon which
         * the player comes into the world, waits for the next tick. */
        void enter() throws Exception {
            // No account is checked; yet the player is told of a server which checks them.
            server.setUsesAuthentication(false);
            for (int turn = 0; turn < 1000; turn++) {
                int before = lines.length();
                byte[] sent = ask('t');
                if (lines.indexOf(" configuration finish_configuration ", before) >= 0) {
                    server.setUsesAuthentication(true);
                    kept = sent;
                    server.getConnection().getConnections().add(connection);
                    return;
                }
                channel.writeInbound(Unpooled.wrappedBuffer(sent));
                connection.tick();
                server.finishTasks();
                receive();
                if (!channel.isOpen()) break;
            }
            throw new IllegalStateException("does not come into the world (see the game's log)");
        }

        /** The connection cut; the game sees it in the next tick. */
        void leave() {
            left = true;
            client.destroy();
            channel.close();
        }

        /** One tick of the client, whose packets the game takes in at once. */
        void act() throws IOException {
            byte[] sent = kept == null ? ask('t') : kept;
            kept = null;
            if (channel.isOpen()) channel.writeInbound(Unpooled.wrappedBuffer(sent));
        }

        /** The client reads what the game has sent it. */
        void receive() throws IOException {
            ByteArrayOutputStream all = new ByteArrayOutputStream();
            for (ByteBuf part; (part = channel.readOutbound()) != null; part.release()) part.readBytes(all, part.readableBytes());
            if (all.size() > 0) ask('b', all.toByteArray());
        }

        /** Asks the client something; keeps the lines it gives and returns its bytes for the game. */
        byte[] ask(char what, byte... with) throws IOException {
            if (left) return new byte[0];
            to.writeByte(what);
            to.writeInt(with.length);
            to.write(with);
            to.flush();
            byte kind = from.readByte();
            String told = new String(from.readNBytes(from.readInt()), StandardCharsets.UTF_8);
            byte[] sent = from.readNBytes(from.readInt());
            if (kind != 'k') throw new IllegalStateException("client of " + name + ": " + told);
            lines.append(told);
            return sent;
        }
    }

    /** A generator which always gives the same value, so that two sides compared draw the same whatever
     * the order of their draws. The other generators, one per entity, go on drawing. */
    private static class Imposed implements RandomSource {
        /** Draws of one tick after which a loop waiting for another value is taken to never end. */
        private static final int TOO_MANY = 100_000_000;
        static int draws;
        final RandomSource drawn;
        private final int value;

        Imposed(RandomSource drawn, int value) {
            this.drawn = drawn;
            this.value = value;
        }

        private <T> T pick(T min, T mid, T max) {
            if (++draws == TOO_MANY) throw new IllegalStateException("draws again until the value changes: scene without `random`");
            return value == 0 ? min : value == 1 ? mid : max;
        }

        @Override public RandomSource fork() { return drawn.fork(); }
        @Override public PositionalRandomFactory forkPositional() { return drawn.forkPositional(); }
        @Override public void setSeed(long seed) { drawn.setSeed(seed); }
        @Override public int nextInt() { return pick(0, Integer.MIN_VALUE, -1); }
        @Override public int nextInt(int bound) { return pick(0, bound / 2, bound - 1); }
        @Override public long nextLong() { return pick(0L, Long.MIN_VALUE, -1L); }
        @Override public boolean nextBoolean() { return pick(false, true, true); }
        @Override public float nextFloat() { return pick(0.0F, 0.5F, Math.nextDown(1.0F)); }
        @Override public double nextDouble() { return pick(0.0, 0.5, Math.nextDown(1.0)); }
        @Override public double nextGaussian() { return pick(-2.0, 0.0, 2.0); }
    }
}

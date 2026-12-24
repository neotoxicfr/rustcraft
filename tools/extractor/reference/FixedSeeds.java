import java.io.IOException;
import java.io.InputStream;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassTransform;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.CodeElement;
import java.lang.classfile.CodeTransform;
import java.lang.classfile.MethodModel;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDescs;
import java.lang.constant.MethodTypeDesc;
import java.lang.instrument.ClassFileTransformer;
import java.lang.instrument.Instrumentation;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.ProtectionDomain;
import java.time.Instant;
import java.time.ZoneOffset;
import java.time.ZonedDateTime;
import java.util.Collections;
import java.util.List;
import java.util.Queue;
import java.util.Random;
import java.util.concurrent.AbstractExecutorService;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ConcurrentLinkedQueue;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.locks.LockSupport;
import java.util.function.BooleanSupplier;

/**
 * Java agent of the reference server ({@code RefServer}): everything the game takes from outside its
 * world becomes a known value, so that two runs give the same bytes. It rewrites the game's classes
 * in memory while they load; no file is touched.
 *
 * <ul>
 * <li>randomness, three doors: the seed of every generator created without one, the generators
 *     "of a thread", list shuffles without a generator;
 * <li>dates (the clock itself has a setter in the game, which {@code RefServer} uses);
 * <li>threads: the work handed to the game's pools waits in one queue, which the server thread runs
 *     itself while it has nothing else to do. Even one background thread at its side would let chunks
 *     arrive in another order from one run to the next, and mobs spawn elsewhere;
 * <li>the order in which Java's small fixed sets and maps are read, drawn at each start: the only class
 *     of Java itself rewritten, beforehand ({@code main}), as an agent comes too late for it;
 * <li>the order in which chunks are decorated is reported.
 * </ul>
 */
public class FixedSeeds {
    /** Next seed on the server thread. A counter: one constant would give every entity the same UUID. */
    private static long seed;
    /** Background work (generation) has its own, or it would shift the server thread's. */
    private static final AtomicLong WORKER_SEED = new AtomicLong();
    private static Random shuffles;

    /** A plain day: some features look for Halloween. */
    private static final Instant DATE = Instant.parse("2026-06-15T12:00:00Z");
    static volatile boolean realDate;
    /** Game time elapsed since the start of the scene, in nanoseconds: 50 ms a tick. */
    static volatile long elapsed;

    /** Everything back to the state of a fresh start. */
    static void reset(long n) {
        restart(n);
        WORKER_SEED.set(1L << 40);
        elapsed = 0;
    }

    /** The server thread's randomness back to a known state. */
    static void restart(long n) {
        seed = n;
        shuffles = new Random(n);
    }

    // ---- called by the game once rewritten ----

    public static long next() {
        return thread().getName().equals("Server thread") ? seed++ : WORKER_SEED.getAndIncrement();
    }

    public static void shuffle(List<?> list) {
        Collections.shuffle(list, shuffles);
    }

    public static Instant instant() {
        return realDate ? Instant.now() : DATE.plusNanos(elapsed);
    }

    public static ZonedDateTime date() {
        return realDate ? ZonedDateTime.now() : instant().atZone(ZoneOffset.UTC);
    }

    public static long millis() {
        return instant().toEpochMilli();
    }

    /** The thread which runs the queue; without one, the game's pools work as usual. */
    static volatile Thread runner;
    private static final Queue<Runnable> TASKS = new ConcurrentLinkedQueue<>();
    /** What the game sees as the current thread during a queued task, which it expects elsewhere than
     * on the server thread. Never started. */
    private static final Thread WORKER = new Thread("Worker-Main-1");
    private static int depth;
    /** Runs one of the tasks the game keeps for its server thread, if there is one. */
    static BooleanSupplier serverTask = () -> false;

    public static ExecutorService queued(ExecutorService pool) {
        return new AbstractExecutorService() {
            @Override
            public void execute(Runnable task) {
                if (runner == null) pool.execute(task);
                else TASKS.add(task);
            }

            @Override public void shutdown() { pool.shutdown(); }
            @Override public List<Runnable> shutdownNow() { return pool.shutdownNow(); }
            @Override public boolean isShutdown() { return pool.isShutdown(); }
            @Override public boolean isTerminated() { return pool.isTerminated(); }
            @Override public boolean awaitTermination(long time, TimeUnit unit) throws InterruptedException {
                return pool.awaitTermination(time, unit);
            }
        };
    }

    /** Runs the oldest queued task, if there is one and this is the thread for it. */
    static boolean runTask() {
        Runnable task = Thread.currentThread() == runner ? TASKS.poll() : null;
        if (task == null) return false;
        depth++;
        try {
            task.run();
        } finally {
            depth--;
        }
        return true;
    }

    public static Thread thread() {
        Thread t = Thread.currentThread();
        return depth > 0 && t == runner ? WORKER : t;
    }

    public static void park(Object blocker, long nanos) {
        if (!runTask()) LockSupport.parkNanos(blocker, nanos);
    }

    public static Object join(CompletableFuture<?> future) {
        if (Thread.currentThread() == runner) {
            while (!future.isDone())
                if (!runServerTask() && !runTask()) throw new IllegalStateException("waits for something no task will bring");
        }
        return future.join();
    }

    /** While a queued task waits, the game's server thread goes on: a cat placed with its village asks
     * it for a chunk. The server thread which waits itself does nothing else. */
    private static boolean runServerTask() {
        if (depth == 0) return false;
        int before = depth;
        depth = 0;
        try {
            return serverTask.getAsBoolean();
        } finally {
            depth = before;
        }
    }

    // ---- rewriting ----

    /** Writes into the folder the class of Java which holds its small fixed sets and maps, without the
     * clock it draws their order from; {@code reference.py} starts the game with it. */
    public static void main(String[] args) throws IOException {
        String name = "java/util/ImmutableCollections.class";
        byte[] bytes;
        try (InputStream in = Object.class.getModule().getResourceAsStream(name)) {
            bytes = in.readAllBytes();
        }
        ClassFile cf = ClassFile.of();
        boolean[] found = {false};
        byte[] out = cf.transformClass(cf.parse(bytes), ClassTransform.transformingMethodBodies((code, e) -> {
            if (e instanceof InvokeInstruction call && call.name().equalsString("nanoTime")) {
                found[0] = true;
                code.lconst_0();
            } else {
                code.with(e);
            }
        }));
        if (!found[0]) throw new IllegalStateException("this Java draws the order of its sets from something else");
        Path file = Path.of(args[0], name);
        Files.createDirectories(file.getParent());
        Files.write(file, out);
    }

    private static final ClassDesc HERE = ClassDesc.of("FixedSeeds");
    private static final MethodTypeDesc LONG = MethodTypeDesc.of(ConstantDescs.CD_long);

    public static void premain(String args, Instrumentation inst) {
        inst.addTransformer(new ClassFileTransformer() {
            @Override
            public byte[] transform(ClassLoader loader, String name, Class<?> c, ProtectionDomain d, byte[] bytes) {
                if (name == null || !name.startsWith("net/minecraft/")) return null;
                try {
                    return switch (name) {
                        case "net/minecraft/world/level/levelgen/RandomSupport" -> body(bytes, "generateUniqueSeed",
                            code -> code.invokestatic(HERE, "next", LONG).lreturn());
                        case "net/minecraft/util/RandomSource" -> {
                            ClassDesc source = ClassDesc.of("net.minecraft.util.RandomSource");
                            yield body(bytes, "createThreadLocalInstance", code -> code.invokestatic(HERE, "next", LONG)
                                .invokestatic(source, "createThreadLocalInstance", MethodTypeDesc.of(source, ConstantDescs.CD_long), true)
                                .areturn());
                        }
                        case "net/minecraft/world/level/chunk/ChunkGenerator" -> reportDecoration(bytes);
                        case "net/minecraft/resources/ResourceKey" -> keyHash(bytes);
                        default -> asksOutside(bytes) ? calls(bytes) : null;
                    };
                } catch (Throwable e) {
                    // The JVM would silently keep the original class.
                    e.printStackTrace();
                    Runtime.getRuntime().halt(3);
                    return null;
                }
            }
        });
    }

    private interface Body {
        void write(CodeBuilder code);
    }

    /** A new body for the method of this name without parameters. */
    private static byte[] body(byte[] bytes, String method, Body body) {
        ClassFile cf = ClassFile.of();
        boolean[] found = {false};
        byte[] out = cf.transformClass(cf.parse(bytes), (b, e) -> {
            if (e instanceof MethodModel m && m.methodName().equalsString(method) && m.methodTypeSymbol().parameterCount() == 0) {
                found[0] = true;
                b.withMethodBody(m.methodName(), m.methodType(), m.flags().flagsMask(), body::write);
            } else {
                b.with(e);
            }
        });
        if (!found[0]) throw new IllegalStateException("no method " + method);
        return out;
    }

    /** `reference.py` has Java give all objects the same hash code, or the game's maps would be read in
     * another order at each start. The keys of the registries, the most used by far, have none of their
     * own: one from their content spares a third of the time this costs. */
    private static byte[] keyHash(byte[] bytes) {
        ClassFile cf = ClassFile.of();
        ClassDesc key = ClassDesc.of("net.minecraft.resources.ResourceKey"), id = ClassDesc.of("net.minecraft.resources.Identifier");
        return cf.transformClass(cf.parse(bytes), ClassTransform.endHandler(c ->
            c.withMethodBody("hashCode", MethodTypeDesc.of(ConstantDescs.CD_int), ClassFile.ACC_PUBLIC, code -> code
                .aload(0).getfield(key, "registryName", id).invokevirtual(id, "hashCode", MethodTypeDesc.of(ConstantDescs.CD_int))
                .loadConstant(31).imul()
                .aload(0).getfield(key, "identifier", id).invokevirtual(id, "hashCode", MethodTypeDesc.of(ConstantDescs.CD_int))
                .iadd().ireturn())));
    }

    /** `RefServer.decorated` called at the start of each chunk's decoration. */
    private static byte[] reportDecoration(byte[] bytes) {
        ClassFile cf = ClassFile.of();
        boolean[] found = {false};
        byte[] out = cf.transformClass(cf.parse(bytes), ClassTransform.transformingMethodBodies(
            m -> m.methodName().equalsString("applyBiomeDecoration"),
            new CodeTransform() {
                @Override
                public void atStart(CodeBuilder code) {
                    found[0] = true;
                    code.aload(1).aload(2).invokestatic(ClassDesc.of("RefServer"), "decorated", MethodTypeDesc.of(ConstantDescs.CD_void,
                        ClassDesc.of("net.minecraft.world.level.WorldGenLevel"), ClassDesc.of("net.minecraft.world.level.chunk.ChunkAccess")));
                }

                @Override
                public void accept(CodeBuilder code, CodeElement e) {
                    code.with(e);
                }
            }));
        if (!found[0]) throw new IllegalStateException("no decoration method");
        return out;
    }

    /** Names a class must hold to call one of `redirect`'s methods. */
    private static final String[] MARKS = {
        "java/time/Instant", "java/time/ZonedDateTime", "java/util/Date", "currentTimeMillis", "shuffle",
        "net/minecraft/TracingExecutor", "currentThread", "java/util/concurrent/locks/LockSupport", "java/util/concurrent/CompletableFuture"
    };

    /** Quick look at the raw bytes: parsing every class of the game would cost seconds. */
    private static boolean asksOutside(byte[] bytes) {
        String text = new String(bytes, StandardCharsets.ISO_8859_1);
        for (String mark : MARKS) if (text.contains(mark)) return true;
        return false;
    }

    private static byte[] calls(byte[] bytes) {
        ClassFile cf = ClassFile.of();
        return cf.transformClass(cf.parse(bytes), ClassTransform.transformingMethodBodies((code, e) -> {
            if (!(e instanceof InvokeInstruction call) || !redirect(code, call)) code.with(e);
        }));
    }

    private static boolean redirect(CodeBuilder code, InvokeInstruction call) {
        String what = call.owner().asInternalName() + "." + call.name().stringValue() + call.type().stringValue();
        switch (what) {
            case "java/time/Instant.now()Ljava/time/Instant;" -> code.invokestatic(HERE, "instant", call.typeSymbol());
            case "java/time/ZonedDateTime.now()Ljava/time/ZonedDateTime;" -> code.invokestatic(HERE, "date", call.typeSymbol());
            case "java/lang/System.currentTimeMillis()J" -> code.invokestatic(HERE, "millis", LONG);
            case "java/util/Date.<init>()V" -> code.invokestatic(HERE, "millis", LONG)
                .invokespecial(ClassDesc.of("java.util.Date"), "<init>", MethodTypeDesc.of(ConstantDescs.CD_void, ConstantDescs.CD_long));
            case "java/util/Collections.shuffle(Ljava/util/List;)V" -> code.invokestatic(HERE, "shuffle", call.typeSymbol());
            case "net/minecraft/TracingExecutor.<init>(Ljava/util/concurrent/ExecutorService;)V" -> {
                ClassDesc pool = ClassDesc.of("java.util.concurrent.ExecutorService");
                code.invokestatic(HERE, "queued", MethodTypeDesc.of(pool, pool)).with(call);
            }
            case "java/lang/Thread.currentThread()Ljava/lang/Thread;" -> code.invokestatic(HERE, "thread", call.typeSymbol());
            case "java/util/concurrent/locks/LockSupport.parkNanos(Ljava/lang/Object;J)V" -> code.invokestatic(HERE, "park", call.typeSymbol());
            case "java/util/concurrent/CompletableFuture.join()Ljava/lang/Object;" -> code.invokestatic(HERE, "join",
                MethodTypeDesc.of(ConstantDescs.CD_Object, ClassDesc.of("java.util.concurrent.CompletableFuture")));
            default -> {
                return false;
            }
        }
        return true;
    }
}

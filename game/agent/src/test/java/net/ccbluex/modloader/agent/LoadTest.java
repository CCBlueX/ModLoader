package net.ccbluex.modloader.agent;

import static java.nio.file.StandardCopyOption.REPLACE_EXISTING;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.BufferedReader;
import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.attribute.FileTime;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.TimeUnit;
import java.util.jar.Attributes;
import java.util.jar.JarEntry;
import java.util.jar.JarOutputStream;
import java.util.jar.Manifest;
import javax.tools.ToolProvider;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.Timeout;
import org.junit.jupiter.api.io.TempDir;

/**
 * Runs the built command line tool and modloader.jar against a JVM that looks like a game without a mod framework.
 *
 * @agent claude-fable-5-2
 * @agent claude-opus-5-5
 * @agent gemini-4-neon
 * @agent kimi-k3.1-pro
 */
// Its own thread: a test blocked reading a game that hangs fails instead of holding the whole run.
@Timeout(value = 1, unit = TimeUnit.MINUTES, threadMode = Timeout.ThreadMode.SEPARATE_THREAD)
class LoadTest {

    private static final String GAME_JAVA = testJava();
    private static final Path PTRACE_HELPER = buildPtraceHelper();

    private Process game;
    private List<String> progress = List.of();
    private BufferedReader gameOutput;

    @BeforeEach
    void startGame() throws IOException {
        List<String> command = new ArrayList<>(List.of(GAME_JAVA, "-Xmx64m"));
        if (injection()) {
            command.add("-XX:+DisableAttachMechanism");
        }
        command.addAll(List.of("-cp", System.getProperty("java.class.path"), "net.minecraft.server.Main"));
        ProcessBuilder launcher = new ProcessBuilder(command).redirectError(ProcessBuilder.Redirect.DISCARD);
        if (PTRACE_HELPER != null) {
            launcher.environment().put("LD_PRELOAD", PTRACE_HELPER.toString());
        }
        game = launcher.start();
        gameOutput = game.inputReader();
        assertEquals("started", gameOutput.readLine());
    }

    boolean injection() {
        return false;
    }

    @AfterEach
    void stopGame() throws InterruptedException {
        // A normal exit lets the agent delete what it unpacked; a game stuck in a load gets no other chance.
        game.destroy();
        if (!game.waitFor(10, TimeUnit.SECONDS)) {
            game.destroyForcibly().waitFor();
        }
    }

    @Test
    void loadsOnceUnloadsAndLoadsAgain() throws Exception {
        String example = System.getProperty("example.jar");

        assertEquals("loaded example (Fabric)", cli("load", example));
        assertEquals("[example] loaded", gameOutput.readLine());
        assertEquals("example is already loaded", cli("load", example));
        assertEquals("[example] mixin: tick 0 of a test server", send("server"));
        assertEquals("ticked", gameOutput.readLine());

        assertEquals("unloaded example", cli("unload", "example"));
        assertEquals("[example] unloaded", gameOutput.readLine());
        assertEquals("no mods loaded", cli("list"));
        assertEquals("ticked", send("server"));

        assertEquals("loaded example (Fabric)", cli("load", example));
        assertEquals("[example] loaded", gameOutput.readLine());
    }

    @Test
    void tellsTheStepsOfALoad() throws Exception {
        assertEquals("loaded mixed (Fabric)", cli("load", System.getProperty("mixed.jar")).lines().findFirst().orElseThrow());
        assertEquals(List.of("Reading 1 jar", "Preparing mixed", "Compiling mixins", "Waiting for the game",
                "Applying mixins to 6 classes", "Starting mixed"), progress);

        assertEquals("unloaded mixed", cli("unload", "mixed"));
        assertEquals(List.of("Waiting for the game", "Stopping mixed", "Reverting mixins", "Removing mixins",
                "Closing mixed"), progress);

        cli("list");
        assertEquals(List.of(), progress);
    }

    @Test
    void loadsSeveralJarsAsOne(@TempDir Path directory) throws Exception {
        String example = System.getProperty("example.jar");
        String mixed = System.getProperty("mixed.jar");
        Path other = directory.resolve("other.jar");
        try (JarOutputStream out = new JarOutputStream(Files.newOutputStream(other))) {
            entry(out, "other.txt", "no mod".getBytes());
        }
        Path missing = directory.resolve("missing.jar");

        // One jar that cannot load, and none of them does.
        assertEquals("error: " + missing + ": no such file", cli("load", example, missing.toString()));
        assertEquals("error: " + other + " is not a mod of [Fabric, Forge, NeoForge, Quilt]",
                cli("load", example, other.toString(), mixed));
        assertEquals("no mods loaded", cli("list"));

        String loaded = """
                loaded mixed (Fabric)
                loaded example (Fabric)
                  left out: a change to the static initializer of net.minecraft.world.Vault, which has already run
                  left out: mixed.mixin.VaultMixin.closedBefore, which finds no target in net.minecraft.world.Vault""";
        assertEquals(loaded, cli("load", "-D", "mixed.property=set at the load", mixed, example));
        // The mods start in the order given, and the property was set before the first of them.
        assertEquals("mixed loaded with set at the load", gameOutput.readLine());
        assertEquals("[example] loaded", gameOutput.readLine());
        assertEquals("example is already loaded\nmixed is already loaded", cli("load", example, mixed));
    }

    @Test
    void tellsVersionFrameworksAndDirectory() throws Exception {
        assertEquals("26.3\nno mod framework\n" + Path.of("").toAbsolutePath(), cli("instance"));
    }

    @Test
    void mixesIntoLoadedClassAndBack() throws Exception {
        assertEquals("1", send("tick"));
        assertEquals("2", send("tick"));
        assertEquals("ledger, page", send("ledger"));

        // Outside its framework an injector without target is left out too, rather than refusing the mod.
        String loaded = """
                loaded mixed (Fabric)
                  left out: a change to the static initializer of net.minecraft.world.Vault, which has already run
                  left out: mixed.mixin.VaultMixin.closedBefore, which finds no target in net.minecraft.world.Vault""";
        assertEquals(loaded, cli("load", System.getProperty("mixed.jar")));
        assertEquals("mixed loaded", gameOutput.readLine());
        assertEquals("ledger signed by ledger, page signed by page", send("ledger"));
        // The redirected private step counts double, then the injection cancels at three.
        assertEquals("4", send("tick"));
        assertEquals("-1", send("tick"));
        // Accessor, invoker, added interface, added field counted by a lambda, added static with initializer.
        // Then the private members of Vault the mod was compiled against as public: 42 read, 43 written.
        assertEquals("4 1 first:2:102:made1 true 43 1", send("hook"));
        // A constructor injection, and a field initializer the counter that existed before never ran.
        assertEquals("created second as number 2 with history [second]", send("new"));
        assertEquals("second:0", gameOutput.readLine());
        assertEquals("labelled second as number 2", send("label"));
        assertEquals("second", gameOutput.readLine());

        // Another mod coming and going leaves the mixed state alone.
        cli("load", System.getProperty("example.jar"));
        assertEquals("[example] loaded", gameOutput.readLine());
        assertEquals("2", send("tick"));
        assertEquals("2 1 second:1:103:made2 true 44 2", send("hook"));

        assertEquals("unloaded mixed", cli("unload", "mixed"));
        assertEquals("mixed unloaded", gameOutput.readLine());
        assertEquals("3", send("tick"));
        assertEquals("no hook", send("hook"));

        assertEquals(loaded, cli("load", System.getProperty("mixed.jar")));
        assertEquals("mixed loaded", gameOutput.readLine());
        assertEquals("-1", send("tick"));
        assertEquals("3 1 second:1:101:made2 true 45 3", send("hook"));
        assertEquals("shelved book", send("shelve"));
        assertEquals("[rare book] on a bookshelf of the mod", gameOutput.readLine());
    }

    private String send(String command) throws IOException {
        game.outputWriter().write(command + "\n");
        game.outputWriter().flush();
        return gameOutput.readLine();
    }

    @Test
    void modUnloadsItself(@TempDir Path directory) throws Exception {
        Path source = directory.resolve("Fixture.java");
        Files.writeString(source, """
                import net.ccbluex.modloader.api.LoadedMod;
                import net.ccbluex.modloader.api.RuntimeMod;

                public class Fixture implements RuntimeMod {
                    public void load(LoadedMod mod) {
                        mod.unload();
                    }

                    public void unload() {
                        System.out.println("fixture unloaded");
                    }
                }
                """);
        assertEquals(0, ToolProvider.getSystemJavaCompiler()
                .run(null, null, null, "-cp", System.getProperty("api.jar"), "-d", directory.toString(), source.toString()));
        Path jar = directory.resolve("fixture.jar");
        try (JarOutputStream out = new JarOutputStream(Files.newOutputStream(jar))) {
            entry(out, "Fixture.class", Files.readAllBytes(directory.resolve("Fixture.class")));
            entry(out, "META-INF/services/net.ccbluex.modloader.api.RuntimeMod", "Fixture".getBytes());
            entry(out, "fabric.mod.json", "{\"id\": \"fixture\"}".getBytes());
        }

        cli("load", jar.toString());
        assertEquals("fixture unloaded", gameOutput.readLine());
        assertEquals("no mods loaded", cli("list"));
    }

    @Test
    void bundledModNeedsTheModItCameIn(@TempDir Path directory) throws Exception {
        Files.writeString(directory.resolve("Parent.java"), """
                public class Parent {
                    public static String name() {
                        return "parent";
                    }
                }
                """);
        Files.writeString(directory.resolve("Child.java"), """
                import net.ccbluex.modloader.api.LoadedMod;
                import net.ccbluex.modloader.api.RuntimeMod;

                public class Child implements RuntimeMod {
                    public void load(LoadedMod mod) {
                        System.out.println("child sees " + Parent.name());
                    }

                    public void unload() {
                        System.out.println("child unloaded");
                    }
                }
                """);
        assertEquals(0, ToolProvider.getSystemJavaCompiler().run(null, null, null, "-cp", System.getProperty("api.jar"),
                "-d", directory.toString(), directory.resolve("Parent.java").toString(), directory.resolve("Child.java").toString()));
        Path child = directory.resolve("child.jar");
        try (JarOutputStream out = new JarOutputStream(Files.newOutputStream(child))) {
            entry(out, "Child.class", Files.readAllBytes(directory.resolve("Child.class")));
            entry(out, "META-INF/services/net.ccbluex.modloader.api.RuntimeMod", "Child".getBytes());
            entry(out, "fabric.mod.json", "{\"id\": \"child\", \"depends\": {\"parent\": \"*\"}}".getBytes());
        }
        Path parent = directory.resolve("parent.jar");
        try (JarOutputStream out = new JarOutputStream(Files.newOutputStream(parent))) {
            entry(out, "Parent.class", Files.readAllBytes(directory.resolve("Parent.class")));
            entry(out, "META-INF/jars/child.jar", Files.readAllBytes(child));
            entry(out, "fabric.mod.json", "{\"id\": \"parent\", \"jars\": [{\"file\": \"META-INF/jars/child.jar\"}]}".getBytes());
        }

        assertEquals("loaded parent (Fabric)", cli("load", parent.toString()));
        assertEquals("child sees parent", gameOutput.readLine());
        assertEquals(List.of("child", "parent"), cli("list").lines().map(line -> line.split(" ")[0]).sorted().toList());
        assertEquals("unloaded parent", cli("unload", "parent"));
        assertEquals("child unloaded", gameOutput.readLine());
        assertEquals("no mods loaded", cli("list"));
    }

    @Test
    void residentModStaysForTheNextLoad(@TempDir Path directory) throws Exception {
        Files.writeString(directory.resolve("Library.java"), """
                public class Library {
                    public static int starts;
                }
                """);
        Files.writeString(directory.resolve("Client.java"), """
                import net.ccbluex.modloader.api.LoadedMod;
                import net.ccbluex.modloader.api.RuntimeMod;

                public class Client implements RuntimeMod {
                    public void load(LoadedMod mod) {
                        System.out.println("client start " + ++Library.starts);
                    }
                }
                """);
        assertEquals(0, ToolProvider.getSystemJavaCompiler().run(null, null, null, "-cp", System.getProperty("api.jar"),
                "-d", directory.toString(), directory.resolve("Library.java").toString(),
                directory.resolve("Client.java").toString()));
        Path library = directory.resolve("library.jar");
        Manifest manifest = new Manifest();
        manifest.getMainAttributes().put(Attributes.Name.MANIFEST_VERSION, "1.0");
        manifest.getMainAttributes().putValue("ModLoader-Resident", "true");
        try (JarOutputStream out = new JarOutputStream(Files.newOutputStream(library), manifest)) {
            entry(out, "Library.class", Files.readAllBytes(directory.resolve("Library.class")));
            entry(out, "fabric.mod.json", "{\"id\": \"library\"}".getBytes());
        }
        Path client = directory.resolve("client.jar");
        try (JarOutputStream out = new JarOutputStream(Files.newOutputStream(client))) {
            entry(out, "Client.class", Files.readAllBytes(directory.resolve("Client.class")));
            entry(out, "META-INF/services/net.ccbluex.modloader.api.RuntimeMod", "Client".getBytes());
            entry(out, "META-INF/jars/library.jar", Files.readAllBytes(library));
            entry(out, "fabric.mod.json", "{\"id\": \"client\", \"jars\": [{\"file\": \"META-INF/jars/library.jar\"}]}"
                    .getBytes());
        }

        assertEquals("loaded client (Fabric)", cli("load", client.toString()));
        assertEquals("client start 1", gameOutput.readLine());
        assertEquals("unloaded client\n  library stays until the game exits", cli("unload", "client"));
        assertEquals(List.of("library"), cli("list").lines().map(line -> line.split(" ")[0]).toList());
        assertTrue(cli("unload", "library").endsWith("stays until the game exits"));
        assertEquals("loaded client (Fabric)", cli("load", client.toString()));
        assertEquals("client start 2", gameOutput.readLine());
        assertEquals("unloaded client", cli("unload", "client"));

        Path jar = Path.of(System.getProperty("modloader.cli")).resolveSibling("modloader.jar");
        Files.setLastModifiedTime(jar, FileTime.fromMillis(Files.getLastModifiedTime(jar).toMillis() + 1000));
        assertEquals(List.of("library"), cli("list").lines().map(line -> line.split(" ")[0]).toList());
        assertTrue(cli("unload", "library").endsWith("stays until the game exits"));
        assertEquals("loaded client (Fabric)", cli("load", client.toString()));
        assertEquals("client start 3", gameOutput.readLine());
        assertEquals("unloaded client", cli("unload", "client"));
    }

    @Test
    void unloadsModsThatNeedIt(@TempDir Path directory) throws Exception {
        Files.writeString(directory.resolve("Addon.java"), """
                import net.ccbluex.modloader.api.LoadedMod;
                import net.ccbluex.modloader.api.RuntimeMod;

                public class Addon implements RuntimeMod {
                    public void load(LoadedMod mod) {
                    }

                    public void unload() {
                        System.out.println("addon unloaded");
                    }
                }
                """);
        assertEquals(0, ToolProvider.getSystemJavaCompiler().run(null, null, null, "-cp", System.getProperty("api.jar"),
                "-d", directory.toString(), directory.resolve("Addon.java").toString()));
        Path addon = directory.resolve("addon.jar");
        try (JarOutputStream out = new JarOutputStream(Files.newOutputStream(addon))) {
            entry(out, "Addon.class", Files.readAllBytes(directory.resolve("Addon.class")));
            entry(out, "META-INF/services/net.ccbluex.modloader.api.RuntimeMod", "Addon".getBytes());
            entry(out, "fabric.mod.json", "{\"id\": \"addon\", \"depends\": {\"client\": \"*\"}}".getBytes());
        }
        Path client = directory.resolve("client.jar");
        try (JarOutputStream out = new JarOutputStream(Files.newOutputStream(client))) {
            entry(out, "fabric.mod.json", "{\"id\": \"client\"}".getBytes());
        }

        assertEquals("loaded client (Fabric)\nloaded addon (Fabric)", cli("load", client.toString(), addon.toString()));
        assertEquals("unloaded client\n  unloaded with it: addon", cli("unload", "client"));
        assertEquals("addon unloaded", gameOutput.readLine());
        assertEquals("no mods loaded", cli("list"));
    }

    @Test
    void unloadsPairedManagedMod(@TempDir Path directory) throws Exception {
        Files.writeString(directory.resolve("ManagedTarget.java"), """
                import java.lang.ref.WeakReference;
                import net.minecraft.server.Main;

                public class ManagedTarget {
                    public static void track() {
                        Main.trackedLoader = new WeakReference<>(ManagedTarget.class.getClassLoader());
                    }
                }
                """);
        Files.writeString(directory.resolve("ManagerMod.java"), """
                import net.ccbluex.modloader.api.LoadedMod;
                import net.ccbluex.modloader.api.RuntimeMod;

                public class ManagerMod implements RuntimeMod {
                    public void load(LoadedMod mod) {
                        mod.manage("managed-target");
                        ManagedTarget.track();
                    }

                    public void unload() {
                        System.out.println("manager unloaded");
                    }
                }
                """);
        String cp = System.getProperty("api.jar") + File.pathSeparator + System.getProperty("java.class.path");
        assertEquals(0, ToolProvider.getSystemJavaCompiler().run(null, null, null, "-cp", cp, "-d", directory.toString(),
                directory.resolve("ManagedTarget.java").toString(), directory.resolve("ManagerMod.java").toString()));
        Path targetJar = directory.resolve("managed-target.jar");
        try (JarOutputStream out = new JarOutputStream(Files.newOutputStream(targetJar))) {
            entry(out, "ManagedTarget.class", Files.readAllBytes(directory.resolve("ManagedTarget.class")));
            entry(out, "fabric.mod.json", "{\"id\": \"managed-target\"}".getBytes());
        }
        Path managerJar = directory.resolve("manager-mod.jar");
        try (JarOutputStream out = new JarOutputStream(Files.newOutputStream(managerJar))) {
            entry(out, "ManagerMod.class", Files.readAllBytes(directory.resolve("ManagerMod.class")));
            entry(out, "META-INF/services/net.ccbluex.modloader.api.RuntimeMod", "ManagerMod".getBytes());
            entry(out, "fabric.mod.json", "{\"id\": \"manager-mod\"}".getBytes());
        }

        // Unloading the managed target unloads its manager too, running the manager's unload() first.
        assertEquals("loaded manager-mod (Fabric)\nloaded managed-target (Fabric)",
                cli("load", managerJar.toString(), targetJar.toString()));
        assertEquals("unloaded managed-target", cli("unload", "managed-target"));
        assertEquals("manager unloaded", gameOutput.readLine());
        assertEquals("no mods loaded", cli("list"));
        assertEquals("collected", send("gc"));

        // Unloading the manager unloads the managed target as well.
        assertEquals("loaded manager-mod (Fabric)\nloaded managed-target (Fabric)",
                cli("load", managerJar.toString(), targetJar.toString()));
        assertEquals("unloaded manager-mod", cli("unload", "manager-mod"));
        assertEquals("manager unloaded", gameOutput.readLine());
        assertEquals("no mods loaded", cli("list"));
        assertEquals("collected", send("gc"));
    }

    @Test
    void cleansShutdownHookThreadsAndThreadLocals(@TempDir Path directory) throws Exception {
        Files.writeString(directory.resolve("LeakyMod.java"), """
                import java.lang.ref.WeakReference;
                import net.ccbluex.modloader.api.LoadedMod;
                import net.ccbluex.modloader.api.RuntimeMod;
                import net.minecraft.server.Main;

                public class LeakyMod implements RuntimeMod {
                    private static final ThreadLocal<Object> LOCAL = new ThreadLocal<>();

                    public void load(LoadedMod mod) {
                        Main.trackedLoader = new WeakReference<>(LeakyMod.class.getClassLoader());
                        Runtime.getRuntime().addShutdownHook(new Thread(() -> System.out.println("leaked hook")));
                        Thread worker = new Thread(() -> {
                            try {
                                Thread.sleep(60_000);
                            } catch (InterruptedException _) {
                            }
                        }, "leaky-mod-worker");
                        worker.setDaemon(true);
                        worker.start();
                        Main.hook = () -> {
                            LOCAL.set(new LeakyMod());
                            return "leaked";
                        };
                    }

                    public void unload() {
                        Main.hook = null;
                    }
                }
                """);
        String cp = System.getProperty("api.jar") + File.pathSeparator + System.getProperty("java.class.path");
        assertEquals(0, ToolProvider.getSystemJavaCompiler().run(null, null, null, "-cp", cp, "-d", directory.toString(),
                directory.resolve("LeakyMod.java").toString()));
        Path jar = directory.resolve("leaky.jar");
        try (JarOutputStream out = new JarOutputStream(Files.newOutputStream(jar))) {
            entry(out, "LeakyMod.class", Files.readAllBytes(directory.resolve("LeakyMod.class")));
            entry(out, "META-INF/services/net.ccbluex.modloader.api.RuntimeMod", "LeakyMod".getBytes());
            entry(out, "fabric.mod.json", "{\"id\": \"leaky\"}".getBytes());
        }

        assertEquals("loaded leaky (Fabric)", cli("load", jar.toString()));
        assertEquals("leaked", send("hook"));
        assertEquals("unloaded leaky", cli("unload", "leaky"));
        assertEquals("no mods loaded", cli("list"));
        assertEquals("collected", send("gc"));
    }

    @Test
    void unloadsAndReloadsNativeJniLibraryWithLeakedGlobalRef(@TempDir Path directory) throws Exception {
        Path rustSource = directory.resolve("fixture.rs");
        Files.writeString(rustSource, """
                use std::ffi::c_void;
                use std::fs;
                use std::mem::transmute;
                use std::sync::Mutex;

                static MARKER: Mutex<String> = Mutex::new(String::new());

                #[repr(C)]
                struct JNIEnv {
                    functions: *const [*mut c_void; 236],
                }

                #[no_mangle]
                pub extern "system" fn JNI_OnLoad(_vm: *mut c_void, _reserved: *mut c_void) -> i32 {
                    0x0001_0006
                }

                #[no_mangle]
                pub extern "system" fn JNI_OnUnload(_vm: *mut c_void, _reserved: *mut c_void) {
                    if let Ok(path) = MARKER.lock() {
                        if !path.is_empty() {
                            let _ = fs::write(&*path, "unloaded");
                        }
                    }
                }

                #[no_mangle]
                pub unsafe extern "system" fn Java_NativeFixture_ping(
                    env: *mut JNIEnv,
                    cls: *mut c_void,
                    loader: *mut c_void,
                    marker_bytes: *mut c_void,
                ) -> i32 {
                    let fns = *(*env).functions;
                    let new_global_ref: unsafe extern "system" fn(*mut JNIEnv, *mut c_void) -> *mut c_void =
                        transmute(fns[21]);
                    let get_array_length: unsafe extern "system" fn(*mut JNIEnv, *mut c_void) -> i32 =
                        transmute(fns[171]);
                    let get_byte_region: unsafe extern "system" fn(*mut JNIEnv, *mut c_void, i32, i32, *mut i8) =
                        transmute(fns[200]);

                    // Intentionally leak both Class and ClassLoader GlobalRefs (like libjcef.so does).
                    let _ = new_global_ref(env, cls);
                    let _ = new_global_ref(env, loader);

                    let len = get_array_length(env, marker_bytes) as usize;
                    let mut buf = vec![0u8; len];
                    if len > 0 {
                        get_byte_region(env, marker_bytes, 0, len as i32, buf.as_mut_ptr().cast());
                    }
                    if let Ok(mut guard) = MARKER.lock() {
                        *guard = String::from_utf8_lossy(&buf).into_owned();
                    }
                    42
                }
                """);

        String os = System.getProperty("os.name").toLowerCase(Locale.ROOT);
        String libFileName = os.contains("win") ? "native_fixture.dll"
                : (os.contains("mac") || os.contains("darwin")) ? "libnative_fixture.dylib"
                : "libnative_fixture.so";
        Path nativeLib = directory.resolve(libFileName);
        Process rustc = new ProcessBuilder("rustc", "--edition", "2021", "--crate-type", "cdylib",
                "-o", nativeLib.toString(), rustSource.toString())
                .redirectErrorStream(true)
                .start();
        String rustcOutput = new String(rustc.getInputStream().readAllBytes());
        assertEquals(0, rustc.waitFor(), rustcOutput);

        Path marker = directory.resolve("jni-onunload.marker");
        Files.writeString(directory.resolve("NativeFixture.java"), """
                import java.lang.ref.WeakReference;
                import java.nio.charset.StandardCharsets;
                import net.ccbluex.modloader.api.LoadedMod;
                import net.ccbluex.modloader.api.RuntimeMod;
                import net.minecraft.server.Main;

                public class NativeFixture implements RuntimeMod {
                    private static native int ping(ClassLoader loader, byte[] markerPath);

                    public void load(LoadedMod mod) {
                        Main.trackedLoader = new WeakReference<>(NativeFixture.class.getClassLoader());
                        System.load(System.getProperty("native.fixture.lib"));
                        byte[] markerBytes = System.getProperty("native.fixture.marker")
                                .getBytes(StandardCharsets.UTF_8);
                        System.out.println("ping=" + ping(NativeFixture.class.getClassLoader(), markerBytes));
                    }
                }
                """);
        String cp = System.getProperty("api.jar") + File.pathSeparator + System.getProperty("java.class.path");
        assertEquals(0, ToolProvider.getSystemJavaCompiler().run(null, null, null, "-cp", cp, "-d", directory.toString(),
                directory.resolve("NativeFixture.java").toString()));
        Path jar = directory.resolve("nativefixture.jar");
        try (JarOutputStream out = new JarOutputStream(Files.newOutputStream(jar))) {
            entry(out, "NativeFixture.class", Files.readAllBytes(directory.resolve("NativeFixture.class")));
            entry(out, "META-INF/services/net.ccbluex.modloader.api.RuntimeMod", "NativeFixture".getBytes());
            entry(out, "fabric.mod.json", "{\"id\": \"nativefixture\"}".getBytes());
        }

        assertEquals("loaded nativefixture (Fabric)",
                cli("load", "-D", "native.fixture.lib=" + nativeLib,
                        "-D", "native.fixture.marker=" + marker, jar.toString()));
        assertEquals("ping=42", gameOutput.readLine());
        assertEquals("unloaded nativefixture", cli("unload", "nativefixture"));
        assertTrue(Files.exists(marker), "JNI_OnUnload did not run");
        assertEquals("unloaded", Files.readString(marker));
        assertEquals("collected", send("gc"));
        if (os.contains("linux")) {
            String maps = Files.readString(Path.of("/proc/" + game.pid() + "/maps"));
            assertFalse(maps.contains(libFileName), "native library still mapped after unload");
        }

        Files.deleteIfExists(marker);
        assertEquals("loaded nativefixture (Fabric)", cli("load", jar.toString()));
        assertEquals("ping=42", gameOutput.readLine());
        assertEquals("unloaded nativefixture", cli("unload", "nativefixture"));
        assertTrue(Files.exists(marker), "JNI_OnUnload did not run on second unload");
        assertEquals("collected", send("gc"));
    }

    private static String testJava() {
        String java = ProcessHandle.current().info().command().orElseThrow();
        if (!System.getProperty("os.name").toLowerCase(Locale.ROOT).contains("mac")) {
            return java;
        }
        try {
            Path target = Path.of(java).resolveSibling("java-modloader-test");
            Files.copy(Path.of(java), target, REPLACE_EXISTING);
            target.toFile().setExecutable(true);
            target.toFile().deleteOnExit();
            Path entitlements = Files.createTempFile("modloader-entitlements", ".plist");
            Files.writeString(entitlements, """
                    <?xml version="1.0" encoding="UTF-8"?>
                    <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
                    <plist version="1.0"><dict>
                        <key>com.apple.security.get-task-allow</key><true/>
                        <key>com.apple.security.cs.allow-jit</key><true/>
                        <key>com.apple.security.cs.allow-unsigned-executable-memory</key><true/>
                        <key>com.apple.security.cs.disable-library-validation</key><true/>
                    </dict></plist>
                    """);
            entitlements.toFile().deleteOnExit();
            Process signer = new ProcessBuilder("codesign", "--force", "--sign", "-", "--entitlements",
                    entitlements.toString(), target.toString()).inheritIO().start();
            if (signer.waitFor() != 0) {
                throw new IllegalStateException("cannot sign the test JVM");
            }
            return target.toString();
        } catch (IOException e) {
            throw new ExceptionInInitializerError(e);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            throw new ExceptionInInitializerError(e);
        }
    }

    private static Path buildPtraceHelper() {
        if (!System.getProperty("os.name").toLowerCase(Locale.ROOT).contains("linux")) {
            return null;
        }
        try {
            Path directory = Files.createTempDirectory("modloader-ptrace");
            Path source = directory.resolve("allow.c");
            Path library = directory.resolve("allow.so");
            Files.writeString(source, """
                    #define _GNU_SOURCE
                    #include <sys/prctl.h>
                    #include <stddef.h>
                    __attribute__((constructor)) static void allow(void) {
                        prctl(PR_SET_PTRACER, PR_SET_PTRACER_ANY, 0, 0, 0);
                    }
                    """);
            // JUnit starts the game and CLI as siblings; yama otherwise permits only the game's parent.
            Process compiler = new ProcessBuilder("cc", "-shared", "-fPIC", source.toString(), "-o", library.toString())
                    .inheritIO().start();
            if (compiler.waitFor() != 0) {
                throw new IllegalStateException("cannot compile the ptrace test helper");
            }
            source.toFile().deleteOnExit();
            library.toFile().deleteOnExit();
            directory.toFile().deleteOnExit();
            return library;
        } catch (IOException e) {
            throw new ExceptionInInitializerError(e);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            throw new ExceptionInInitializerError(e);
        }
    }

    private String cli(String... arguments) throws IOException, InterruptedException {
        List<String> command = new ArrayList<>(List.of(System.getProperty("modloader.cli")));
        if (injection()) {
            command.add("--inject");
        }
        command.addAll(List.of(arguments));
        command.addAll(List.of("--pid", String.valueOf(game.pid())));
        Path errors = Files.createTempFile("modloader-cli", ".txt");
        try {
            Process cli = new ProcessBuilder(command).redirectError(errors.toFile()).start();
            String output = new String(cli.getInputStream().readAllBytes()).strip();
            cli.waitFor();
            // Standard error has the steps the game reported, then the error when there is one.
            List<String> lines = Files.readAllLines(errors);
            int error = 0;
            while (error < lines.size() && !lines.get(error).startsWith("error: ")) {
                error++;
            }
            progress = lines.subList(0, error);
            return (output + "\n" + String.join("\n", lines.subList(error, lines.size()))).strip();
        } finally {
            Files.deleteIfExists(errors);
        }
    }

    private static void entry(JarOutputStream jar, String name, byte[] content) throws IOException {
        jar.putNextEntry(new JarEntry(name));
        jar.write(content);
        jar.closeEntry();
    }
}

package net.ccbluex.modloader;

import com.google.gson.Gson;
import java.io.IOException;
import java.net.URI;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.FileSystem;
import java.nio.file.FileSystems;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.ArrayList;
import java.util.Collection;
import java.util.Comparator;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.ServiceLoader;
import java.util.Set;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CompletionException;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Executor;
import java.util.concurrent.TimeUnit;
import java.util.function.UnaryOperator;
import java.util.jar.JarFile;
import java.util.jar.Manifest;
import java.util.stream.Stream;
import net.ccbluex.modloader.mixin.MixinManager;
import org.jspecify.annotations.Nullable;

/**
 * The loader inside the game. The agent hands it one command per attach and returns its answer to the caller, both
 * as JSON; the Rust crate has the other side.
 *
 * @agent claude-fable-5-2
 * @agent claude-opus-5-5
 * @agent gemini-4-neon
 */
public final class ModLoader implements UnaryOperator<String>, AutoCloseable {

    private static final Gson GSON = new Gson();

    /**
     * The manifest attribute of a mod that stays until the game exits once loaded, for one that holds what a process
     * can only start once: unloading the mod it came in leaves it, and a later load uses it.
     */
    static final String RESIDENT = "ModLoader-Resident";

    /**
     * {@code items} and {@code properties} are the jars and the system properties of a load, {@code item} is the mod
     * id of an unload, {@code progress} the file for the steps of any request, see {@link Progress}.
     *
     * @agent claude-fable-5-2
     */
    private record Request(String command, @Nullable String item, @Nullable List<String> items,
            @Nullable Map<String, String> properties, @Nullable String progress) {
    }

    /**
     * The answer to {@code instance}. {@code frameworks} also names the ones ModLoader brought in.
     *
     * @agent claude-fable-5-2
     */
    private record Description(String version, String directory, List<String> frameworks, boolean isClient) {
    }

    /**
     * A mod and the jar it came from.
     *
     * @agent claude-fable-5-2
     */
    private record Entry(String id, String framework, String path) {

        Entry(ModFile file) {
            this(file.id, file.framework.name(), file.path.toString());
        }
    }

    /**
     * The answer to {@code load}: of the given jars, {@code mods} has the ones loaded and {@code present} the ones
     * whose mod the game, an earlier load or an earlier jar of this load already had.
     *
     * @agent claude-fable-5-2
     */
    private record Loaded(List<Entry> mods, List<Entry> present, List<String> notes) {
    }

    /** @agent claude-fable-5-2 */
    private record Unloaded(List<String> notes) {
    }

    /** @agent claude-fable-5-2 */
    private record LoadedMods(List<Entry> mods) {
    }

    /** @agent claude-fable-5-2 */
    private record Refusal(String error) {
    }

    /**
     * A resident mod an earlier ModLoader of this game loaded, whose class loader is of that loader's version.
     *
     * @agent claude-opus-5-5
     */
    private record Inherited(ModFile file, URLClassLoader classLoader) {
    }

    private final List<Framework> frameworks = ServiceLoader.load(Framework.class, ModLoader.class.getClassLoader())
            .stream().map(ServiceLoader.Provider::get).sorted(Comparator.comparing(Framework::name)).toList();
    private final Map<String, Mod> mods = new ConcurrentHashMap<>();
    private final Map<String, Inherited> inherited = new ConcurrentHashMap<>();
    private volatile boolean isClosing;
    private final MixinManager mixins;

    public ModLoader(Path lib) throws IOException, ReflectiveOperationException {
        this.mixins = new MixinManager(lib.resolve("mixin"), this::findModClass, this::preMixinClass);
        // Native library lists, Cleaners and shutdown hooks live in internal java.base packages.
        Module base = Object.class.getModule();
        Module own = ModLoader.class.getModule();
        Jvm.openModule(base, "java.lang", own);
        Jvm.openModule(base, "java.util.concurrent", own);
        Jvm.openModule(base, "jdk.internal.loader", own);
        Jvm.openModule(base, "jdk.internal.ref", own);
        Jvm.exportModule(base, "jdk.internal.misc", own);
        for (Framework framework : frameworks) {
            if (framework.isPresent()) {
                framework.share(parent -> new SharedClassLoader(parent, mods.values()));
            }
        }
        for (URLClassLoader resident : earlierResidents()) {
            ModFile file = read(Path.of(URI.create(resident.getURLs()[0].toString())));
            if (file != null) {
                inherited.put(file.id, new Inherited(file, resident));
            }
        }
    }

    /** The class loaders of resident mods that a ModLoader of another modloader.jar loaded into this game. */
    private static Set<URLClassLoader> earlierResidents() throws IOException {
        Set<URLClassLoader> found = new HashSet<>();
        Set<ClassLoader> seen = new HashSet<>();
        for (Class<?> type : Jvm.loadedClasses()) {
            ClassLoader loader = type.getClassLoader();
            if (loader instanceof URLClassLoader urls && seen.add(loader) && loader.getClass() != ModClassLoader.class
                    && loader.getClass().getName().equals(ModClassLoader.class.getName())
                    && urls.getURLs().length > 0) {
                Path jar = Path.of(URI.create(urls.getURLs()[0].toString()));
                if (Files.exists(jar) && isResident(jar)) {
                    found.add(urls);
                }
            }
        }
        return found;
    }

    @Override
    public String apply(String json) {
        Request request = GSON.fromJson(json, Request.class);
        Object answer;
        Progress.to(request.progress());
        try {
            answer = switch (request.command()) {
                case "instance" -> new Description(Instance.version(), Instance.directory().toString(),
                        frameworks.stream().filter(Framework::isPresent).map(Framework::name).toList(),
                        Instance.isClient());
                case "load" -> load(Objects.requireNonNull(request.items(), "load needs jars"), request.properties());
                case "unload" -> unload(Objects.requireNonNull(request.item(), "unload needs a mod id"));
                case "list" -> new LoadedMods(Stream.concat(
                        inherited.values().stream().map(Inherited::file), mods.values().stream().map(mod -> mod.file))
                        .map(Entry::new).toList());
                default -> throw new IllegalArgumentException("unknown command " + request.command());
            };
        } catch (Exception | LinkageError e) {
            // The caller gets the message; the game log gets the trace a mod author needs.
            e.printStackTrace();
            answer = new Refusal(describe(e));
        } finally {
            Progress.to(null);
        }
        return GSON.toJson(answer);
    }

    /**
     * Called by the agent before a newer modloader.jar takes over. Bundled mods go with the mod they came in. The
     * mods of a framework ModLoader brought in go too, though their entrypoints registered what nothing takes back:
     * the next ModLoader brings them in again over classes put back as the game defined them, instead of mixing into
     * what this one changed.
     */
    @Override
    public void close() {
        isClosing = true;
        for (Mod mod : List.copyOf(mods.values())) {
            if (mods.get(mod.id()) == mod && !mod.isResident && mods.values().stream()
                    .noneMatch(other -> other.bundled.contains(mod) || other.managed.contains(mod))) {
                try {
                    unload(mod.id());
                } catch (RuntimeException e) {
                    System.err.println("[ModLoader] " + mod.id() + " stays loaded: " + describe(e));
                }
            }
        }
    }

    private Loaded load(List<String> items, @Nullable Map<String, String> properties) throws Exception {
        // What -D is at launch: set before anything of the mods runs.
        if (properties != null) {
            properties.forEach(System::setProperty);
        }
        List<ModFile> files = new ArrayList<>();
        List<Entry> present = new ArrayList<>();
        List<String> notes = new ArrayList<>();
        Progress.report("Reading " + items.size() + (items.size() == 1 ? " jar" : " jars"));
        for (String item : items) {
            ModFile file = readMod(Path.of(item));
            if (isLoaded(file.id)) {
                present.add(new Entry(file));
            } else if (!file.framework.hasStartedGame() && file.framework.bringsIn(file.id)) {
                notes.add("left out: " + file.path.getFileName() + ", as " + file.framework.name() + " brings "
                        + file.id + " in itself");
            } else {
                files.add(file);
            }
        }
        if (files.isEmpty()) {
            return new Loaded(List.of(), present, notes);
        }
        // The jars and the mods bundled in them load together, as at startup: they may depend on each other.
        List<Mod> loaded = new ArrayList<>();
        List<Mod> given = new ArrayList<>();
        try (Loading loading = Loading.show()) {
            Progress.report("Preparing " + String.join(", ", files.stream().map(file -> file.id).distinct().toList()));
            for (ModFile file : files) {
                // An earlier jar of the load may be the same mod, or bundle it.
                if (loaded.stream().anyMatch(mod -> mod.id().equals(file.id))) {
                    present.add(new Entry(file));
                } else {
                    given.add(open(file, loaded));
                }
            }
            for (Framework framework : frameworks) {
                if (!framework.hasStartedGame()
                        && loaded.stream().anyMatch(mod -> mod.file.framework == framework)) {
                    bringIn(framework, loaded, notes);
                }
            }
            checkDependencies(loaded);
            loaded.forEach(mod -> mods.put(mod.id(), mod));
            for (Mod mod : loaded) {
                if (mod.file.framework.isPresent()) {
                    mod.file.register(mod.classLoader);
                }
            }
            MixinManager.Compilation compilation = hasMixins(loaded) ? compileMixins(mods.values()) : null;
            runOnGameThread(() -> {
                loading.close();
                start(loaded, compilation, notes);
            });
        } catch (Exception | LinkageError e) {
            revert(loaded);
            throw e;
        }
        List<Entry> entries = new ArrayList<>();
        for (Mod mod : given) {
            // A given jar is missing from the load when a framework brought the same mod in.
            (loaded.contains(mod) ? entries : present).add(new Entry(mod.file));
        }
        return new Loaded(entries, present, notes);
    }

    /** A jar given to {@code load}, which has to be a mod. */
    private ModFile readMod(Path jar) throws IOException {
        ModFile file;
        try {
            file = read(jar);
        } catch (IOException e) {
            throw new IOException("cannot read " + jar + ": " + e, e);
        }
        if (file == null) {
            throw new IllegalArgumentException(
                    jar + " is not a mod of " + frameworks.stream().map(Framework::name).toList());
        }
        return file;
    }

    private void checkDependencies(List<Mod> loaded) {
        for (Mod mod : loaded) {
            for (String dependency : mod.file.dependencies()) {
                if (!isLoaded(dependency) && loaded.stream().noneMatch(other -> other.id().equals(dependency))) {
                    throw new IllegalStateException(mod.id() + " needs " + dependency + ", which is not loaded");
                }
            }
        }
    }

    /**
     * On the game thread. As at the game's start, nothing of the mods runs before they have started, and every mod
     * has run its framework entrypoints before the first RuntimeMod.
     */
    private void start(List<Mod> loaded, MixinManager.@Nullable Compilation compilation, List<String> notes) {
        Jvm.hookCurrentThread();
        if (compilation != null) {
            applyMixins(compilation).forEach(skipped -> notes.add("left out: " + skipped));
        }
        Thread thread = Thread.currentThread();
        ClassLoader context = thread.getContextClassLoader();
        try {
            for (Mod mod : loaded) {
                // Libraries look their services up through the thread's class loader, which is the game's.
                thread.setContextClassLoader(mod.classLoader);
                if (!mod.isBundledIn(loaded)) {
                    Progress.report("Starting " + mod.id());
                }
                if (!mod.file.startsAsModule()) {
                    Natives.refreshMainDispatcher(mod.classLoader);
                }
                mod.startInFramework().forEach(skipped -> notes.add("left out: " + skipped));
            }
            for (Mod mod : loaded) {
                if (mod.file.startsAsModule()) {
                    thread.setContextClassLoader(mod.classLoader);
                    Natives.refreshMainDispatcher(mod.classLoader);
                }
            }
            for (Mod mod : loaded) {
                thread.setContextClassLoader(mod.classLoader);
                mod.start();
            }
        } catch (ReflectiveOperationException e) {
            strip(e);
            throw new CompletionException(e);
        } catch (RuntimeException | Error e) {
            strip(e);
            throw e;
        } finally {
            thread.setContextClassLoader(context);
        }
    }

    /** Before the game runs on: a mod that failed to start crashes the game from its hooks while revert compiles. */
    private void strip(Throwable failure) {
        try {
            mixins.strip();
        } catch (ReflectiveOperationException | RuntimeException | LinkageError e) {
            failure.addSuppressed(e);
        }
    }

    /** Takes the mods of a failed load out of the game again. */
    private void revert(List<Mod> loaded) {
        if (loaded.stream().anyMatch(mod -> mods.get(mod.id()) == mod)) {
            // The game may still run code of the mods until their mixins are gone, so their classes stay found.
            MixinManager.Compilation reverted =
                    compileMixins(mods.values().stream().filter(mod -> !loaded.contains(mod)).toList());
            runOnGameThread(() -> {
                applyMixins(reverted);
                loaded.forEach(mod -> mods.remove(mod.id(), mod));
            });
        }
        loaded.forEach(Mod::close);
    }

    /**
     * Adds the mod to {@code loaded}, then the mods bundled in it that the game does not have. A bundled plain
     * library joins the mod's class path.
     */
    private Mod open(ModFile file, List<Mod> loaded) throws IOException {
        Mod mod = new Mod(this, file, new ModClassLoader(file, mods.values(), inheritedLoaders(), mixins),
                isResident(file.path));
        loaded.add(mod);
        for (String entry : file.nestedJars()) {
            Path nested = extract(file.path, entry);
            ModFile nestedFile = read(nested);
            if (nestedFile == null) {
                mod.classLoader.add(nested.toUri().toURL());
                mod.extracted.add(nested);
            } else if (!isLoaded(nestedFile.id)
                    && loaded.stream().noneMatch(other -> other.id().equals(nestedFile.id))) {
                Mod child = open(nestedFile, loaded);
                child.extracted.add(nested);
                (child.isResident ? mod.residents : mod.bundled).add(child);
            } else {
                Files.deleteIfExists(nested);
            }
        }
        return mod;
    }

    private static boolean isResident(Path path) throws IOException {
        try (JarFile jar = new JarFile(path.toFile())) {
            Manifest manifest = jar.getManifest();
            return manifest != null && Boolean.parseBoolean(manifest.getMainAttributes().getValue(RESIDENT));
        }
    }

    /**
     * Puts the mods that come with the framework at the front of {@code loaded}, when it comes in for its mods
     * there. A mod of the load that the framework brings as well gives way to the framework's.
     */
    private void bringIn(Framework framework, List<Mod> loaded, List<String> notes) throws IOException {
        boolean wasPresent = framework.isPresent();
        List<Path> jars = framework.bringIn(
                loaded.stream().map(mod -> mod.file).filter(file -> file.framework == framework).toList());
        if (jars == null) {
            return;
        }
        List<Mod> first = new ArrayList<>();
        List<String> ids = new ArrayList<>();
        for (Path jar : jars) {
            ModFile file = read(jar);
            if (file != null && !isLoaded(file.id)) {
                ids.add(open(file, first).id());
            }
        }
        for (Mod mod : List.copyOf(loaded)) {
            if (first.stream().anyMatch(other -> other.id().equals(mod.id()))) {
                loaded.remove(mod);
                loaded.forEach(other -> {
                    other.bundled.remove(mod);
                    other.residents.remove(mod);
                });
                mod.close();
            }
        }
        loaded.addAll(0, first);
        if (!wasPresent || !ids.isEmpty()) {
            notes.add("brought in " + framework.name() + (ids.isEmpty() ? "" : " with " + String.join(", ", ids)));
        }
    }

    private Unloaded unload(String id) {
        Mod mod = mods.get(id);
        if (mod == null) {
            throw new IllegalArgumentException(
                    inherited.containsKey(id) ? "stays until the game exits" : "not loaded by ModLoader");
        }
        List<Mod> roots = withDependents(mod.root());
        roots.forEach(this::checkUnload);
        List<String> notes = new ArrayList<>();
        if (roots.size() > 1) {
            notes.add("unloaded with it: " + String.join(", ", roots.stream().skip(1).map(Mod::id).toList()));
        }
        List<String> residents = new ArrayList<>();
        roots.forEach(root -> root.collectResidents(residents));
        if (!residents.isEmpty()) {
            notes.add(String.join(", ", residents) + (residents.size() == 1 ? " stays" : " stay")
                    + " until the game exits");
        }
        roots = null;
        Framework framework = mod.file.framework;
        Runnable task = mod::unload;
        mod = null;
        runOnGameThread(task);
        task = null;
        Jvm.forceGc();
        if (framework.isPresent() && !framework.hasStartedGame()) {
            notes.add(framework.name() + " and the mods that came with it stay until the game exits");
        }
        return new Unloaded(notes);
    }

    /**
     * {@code root} and the roots of the loaded mods that need a mod of it or of one already listed: they cannot run
     * without it.
     */
    List<Mod> withDependents(Mod root) {
        List<Mod> roots = new ArrayList<>(List.of(root));
        for (int i = 0; i < roots.size(); i++) {
            Mod going = roots.get(i);
            for (Mod other : mods.values()) {
                if (roots.stream().noneMatch(listed -> listed.holds(other.id()))
                        && other.file.dependencies().stream().anyMatch(going::holds)) {
                    roots.add(other.root());
                }
            }
        }
        return roots;
    }

    @Nullable Mod mod(String id) {
        return mods.get(id);
    }

    /** Runs on the game thread after every {@code RuntimeMod.unload()} returns. */
    void finishUnload(List<Mod> going) {
        going.forEach(mod -> mods.remove(mod.id(), mod));
        if (hasMixins(going)) {
            Progress.report("Reverting mixins");
            applyMixins();
        } else if (mods.isEmpty()) {
            mixins.clear();
        }
        Set<ClassLoader> loaders = new HashSet<>(going.size());
        for (Mod mod : going) {
            loaders.add(mod.classLoader);
        }
        Loading.dropWidgets(loaders);
        Natives.removeShutdownHooks(loaders);
        Natives.cleanThreads(loaders, ModLoader.class.getClassLoader().getParent());
        Natives.cleanExecutors(loaders);
        Natives.cleanKotlin(loaders);
        // Drain pending finalizers (e.g. JCEF CefFrame_N/CefRequest_N) while their native libraries are still loaded.
        runFinalization();
        Progress.report("Closing " + String.join(", ",
                going.stream().filter(mod -> !mod.isBundledIn(going)).map(Mod::id).toList()));
        // Reverse order so bundled/managed mods unload before the mod that brought them in.
        for (int i = going.size() - 1; i >= 0; i--) {
            going.get(i).close();
        }
        loaders.clear();
        going.clear();
        // Run finalizers of any objects freed by releaseGlobalRefs so their ClassLoader can collect on the next GC.
        runFinalization();
    }

    @SuppressWarnings("removal")
    private static void runFinalization() {
        System.gc();
        System.runFinalization();
    }

    /** Throws when the mod cannot go: before anything of it runs its unload, which could not be undone. */
    void checkUnload(Mod mod) {
        if (mod.isResident) {
            throw new IllegalStateException("stays until the game exits");
        }
        if (!mod.canUnload() && !(isClosing && !mod.file.framework.hasStartedGame())) {
            throw new IllegalStateException("what its " + mod.file.framework.name()
                    + " entrypoints registered cannot be undone; restart the game");
        }
    }

    /**
     * Brings the game's classes in line with the mixins of the mods loaded right now.
     *
     * @return what the mixins ask for that had to be left out and was not left out before
     */
    List<String> applyMixins() {
        return applyMixins(compileMixins(mods.values()));
    }

    static boolean hasMixins(List<Mod> mods) {
        return mods.stream().anyMatch(mod -> !mod.file.mixinConfigs().isEmpty());
    }

    private MixinManager.Compilation compileMixins(Collection<Mod> wanted) {
        Map<String, List<String>> configs = new HashMap<>();
        Set<String> relaxed = new HashSet<>();
        List<URL> jars = new ArrayList<>();
        for (Mod mod : wanted) {
            if (!mod.file.mixinConfigs().isEmpty()) {
                configs.put(mod.id(), mod.file.mixinConfigs());
            }
            if (!mod.file.framework.isStrict()) {
                relaxed.add(mod.id());
            }
            jars.addAll(List.of(mod.classLoader.getURLs()));
        }
        List<Framework.Replacement> replacements = frameworks.stream().filter(Framework::hasStartedGame)
                .flatMap(framework -> framework.replacements().stream()).toList();
        return mixins.compile(configs, relaxed, replacements, jars);
    }

    private List<String> applyMixins(MixinManager.Compilation compilation) {
        try {
            return mixins.apply(compilation);
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }

    private @Nullable Class<?> findModClass(String name) {
        for (Mod mod : mods.values()) {
            Class<?> found = mod.classLoader.findOwnClass(name);
            if (found != null) {
                return found;
            }
        }
        return ModClassLoader.findInherited(inheritedLoaders(), name);
    }

    private List<URLClassLoader> inheritedLoaders() {
        return inherited.values().stream().map(Inherited::classLoader).toList();
    }

    private byte @Nullable [] preMixinClass(String name) {
        for (Framework framework : frameworks) {
            byte[] bytes = framework.isPresent() ? framework.preMixinClass(name) : null;
            if (bytes != null) {
                return bytes;
            }
        }
        return null;
    }

    /** The jar as the framework the game runs describes it, else as any framework does. */
    private @Nullable ModFile read(Path jar) throws IOException {
        ModFile foreign = null;
        for (Framework framework : frameworks) {
            ModFile file = framework.read(jar);
            if (file != null && framework.isPresent()) {
                return file;
            }
            if (foreign == null) {
                foreign = file;
            }
        }
        return foreign;
    }

    private boolean isLoaded(String id) {
        return id.equals("minecraft") || id.equals("java") || mods.containsKey(id) || inherited.containsKey(id)
                || frameworks.stream().anyMatch(framework -> framework.isPresent() && framework.isLoaded(id));
    }

    private static Path extract(Path jar, String entry) throws IOException {
        Path own = Instance.ownDirectory();
        Path file = own == null
                ? Files.createTempFile("modloader-", ".jar")
                : Files.createTempFile(Files.createDirectories(own.resolve("tmp")), "modloader-", ".jar");
        file.toFile().deleteOnExit();
        try (FileSystem files = FileSystems.newFileSystem(jar)) {
            Files.copy(files.getPath(entry), file, StandardCopyOption.REPLACE_EXISTING);
        }
        return file;
    }

    /** The message, or the exception's name when it has none. */
    static String describe(Throwable e) {
        String message = e.getMessage();
        return message == null ? e.toString() : message;
    }

    /**
     * The client thread when there is a client, else the calling thread: a dedicated server has no static handle.
     * A singleplayer world's server waits meanwhile, so it runs no code of a mod halfway in.
     */
    private static void runOnGameThread(Runnable task) {
        Progress.report("Waiting for the game");
        Object minecraft = null;
        Object server = null;
        if (Instance.isClient()) {
            try {
                ClassLoader game = ModLoader.class.getClassLoader();
                Class<?> type = Class.forName("net.minecraft.client.Minecraft", false, game);
                minecraft = type.getMethod("getInstance").invoke(null);
                server = minecraft == null ? null : type.getMethod("getSingleplayerServer").invoke(minecraft);
            } catch (ReflectiveOperationException e) {
                throw new IllegalStateException(e);
            }
        }
        if (!(minecraft instanceof Executor client)) {
            task.run();
            return;
        }
        CountDownLatch parked = new CountDownLatch(1);
        CountDownLatch done = new CountDownLatch(1);
        try {
            if (server instanceof Executor executor) {
                executor.execute(() -> {
                    parked.countDown();
                    try {
                        done.await();
                    } catch (InterruptedException _) {
                        Thread.currentThread().interrupt();
                    }
                });
                // A server that takes no more tasks has stopped ticking as well.
                parked.await(10, TimeUnit.SECONDS);
            }
            CompletableFuture.runAsync(task, client).join();
        } catch (CompletionException e) {
            throw e.getCause() instanceof RuntimeException cause ? cause : e;
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            throw new IllegalStateException(e);
        } finally {
            done.countDown();
        }
    }
}

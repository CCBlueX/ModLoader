package net.ccbluex.modloader;

import java.io.IOException;
import java.io.InputStream;
import java.io.UncheckedIOException;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.reflect.AccessFlag;
import java.lang.module.Configuration;
import java.lang.module.ModuleDescriptor;
import java.lang.module.ModuleFinder;
import java.lang.module.ModuleReader;
import java.lang.module.ModuleReference;
import java.net.JarURLConnection;
import java.net.URI;
import java.net.URISyntaxException;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.security.CodeSource;
import java.security.cert.Certificate;
import java.util.Arrays;
import java.util.Collection;
import java.util.Collections;
import java.util.Enumeration;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.jar.JarEntry;
import java.util.jar.JarFile;
import net.ccbluex.modloader.mixin.MixinManager;
import org.jspecify.annotations.Nullable;

/**
 * Loads one mod. Sees the game through its parent and the other loaded mods as siblings.
 *
 * @agent claude-fable-5-2
 * @agent claude-opus-5-5
 * @agent gemini-4-neon
 */
public final class ModClassLoader extends URLClassLoader {

    static {
        // Siblings look classes up in each other; one lock per loader would let two of them deadlock.
        registerAsParallelCapable();
    }

    /**
     * Packages of a library the mods bring in a version the game's copy lacks members of, which the game's own code does
     * not use: the game's copy would take the mods' place but for some classes of it, and break the rest.
     */
    private static final Set<String> ownPackages = ConcurrentHashMap.newKeySet();
    /** Whether the game's own classes name a package, by package; see {@link #usedByGame}. */
    private static final Map<String, Boolean> gamePackages = new ConcurrentHashMap<>();

    private final ModFile file;
    private final Path jar;
    private final Collection<Mod> mods;
    private final List<URLClassLoader> inherited;
    private final MixinManager mixins;
    private final Set<String> own = new HashSet<>();

    ModClassLoader(ModFile file, Collection<Mod> mods, List<URLClassLoader> inherited, MixinManager mixins)
            throws IOException {
        super(file.id, new URL[] {file.path.toUri().toURL()}, ModLoader.class.getClassLoader());
        this.file = file;
        this.jar = file.path;
        this.mods = mods;
        this.inherited = inherited;
        this.mixins = mixins;
        Jvm.trackClassLoader(this);
        preferOwn(jar);
    }

    void add(URL library) throws IOException {
        addURL(library);
        try {
            preferOwn(Path.of(library.toURI()));
        } catch (URISyntaxException e) {
            throw new IllegalArgumentException(e);
        }
    }

    /** Takes the jar's packages from the mods first when the game has an older copy of the library, see {@link #ownPackages}. */
    private void preferOwn(Path library) throws IOException {
        ClassLoader game = getParent();
        Set<String> shared = new HashSet<>();
        boolean isOlder = false;
        try (JarFile file = new JarFile(library.toFile())) {
            for (JarEntry entry : (Iterable<JarEntry>) file.stream()::iterator) {
                String path = entry.getName();
                if (!path.endsWith(".class") || !path.contains("/") || path.startsWith("META-INF/")) {
                    continue;
                }
                try (InputStream theirs = game.getResourceAsStream(path)) {
                    if (theirs == null) {
                        continue;
                    }
                    shared.add(path.substring(0, path.lastIndexOf('/')));
                    isOlder |= !isOlder && lacks(theirs.readAllBytes(), file.getInputStream(entry).readAllBytes());
                }
            }
        }
        if (isOlder) {
            shared.removeAll(usedByGame(shared));
            own.addAll(shared);
            ownPackages.addAll(shared);
        }
    }

    /** Whether the game's class lacks a member the mod's class of the same name has. */
    private static boolean lacks(byte[] theirs, byte[] ours) {
        if (Arrays.equals(theirs, ours)) {
            return false;
        }
        ClassModel game = ClassFile.of().parse(theirs);
        Set<String> members = new HashSet<>();
        game.methods().forEach(method -> members.add(method.methodName().stringValue() + method.methodType().stringValue()));
        game.fields().forEach(field -> members.add(field.fieldName().stringValue() + ":" + field.fieldType().stringValue()));
        ClassModel mod = ClassFile.of().parse(ours);
        return mod.methods().stream().filter(method -> !method.flags().has(AccessFlag.PRIVATE))
                .anyMatch(method -> !members.contains(method.methodName().stringValue() + method.methodType().stringValue()))
                || mod.fields().stream().filter(field -> !field.flags().has(AccessFlag.PRIVATE))
                        .anyMatch(field -> !members.contains(field.fieldName().stringValue() + ":" + field.fieldType().stringValue()));
    }

    /** The packages a class of the game itself (Minecraft's {@code net/minecraft} and {@code com/mojang}) names. */
    private static Set<String> usedByGame(Set<String> packages) {
        Set<String> unknown = new HashSet<>(packages);
        unknown.removeAll(gamePackages.keySet());
        if (!unknown.isEmpty()) {
            Set<String> used = new HashSet<>(unknown);
            URL game = ModClassLoader.class.getClassLoader().getResource("net/minecraft/server/MinecraftServer.class");
            try {
                if (game != null && game.openConnection() instanceof JarURLConnection connection) {
                    used.clear();
                    JarFile file = connection.getJarFile();
                    for (JarEntry entry : (Iterable<JarEntry>) file.stream()::iterator) {
                        String path = entry.getName();
                        if (path.endsWith(".class")
                                && (path.startsWith("net/minecraft/") || path.startsWith("com/mojang/"))) {
                            String constants = new String(file.getInputStream(entry).readAllBytes(),
                                    StandardCharsets.ISO_8859_1);
                            unknown.stream().filter(pkg -> constants.contains(pkg + "/")).forEach(used::add);
                        }
                    }
                }
            } catch (IOException _) {
                used.addAll(unknown);
            }
            unknown.forEach(pkg -> gamePackages.put(pkg, used.contains(pkg)));
        }
        Set<String> used = new HashSet<>();
        packages.stream().filter(gamePackages::get).forEach(used::add);
        return used;
    }

    /**
     * Makes the mod's packages a module in a new layer below {@code parent}, for frameworks that look mods up
     * by module. Has to happen before the first class of the mod loads.
     */
    public ModuleLayer defineModule(String name, ModuleLayer parent) throws IOException {
        ModuleDescriptor.Builder descriptor = ModuleDescriptor.newAutomaticModule(name);
        try (JarFile file = new JarFile(jar.toFile())) {
            for (JarEntry entry : (Iterable<JarEntry>) file.stream()::iterator) {
                String path = entry.getName();
                if (path.endsWith(".class") && path.contains("/") && !path.startsWith("META-INF/")) {
                    descriptor.packages(Set.of(path.substring(0, path.lastIndexOf('/')).replace('/', '.')));
                } else if (path.startsWith("META-INF/services/") && !entry.isDirectory()) {
                    // A module's services are only found when its descriptor names them.
                    String services = new String(file.getInputStream(entry).readAllBytes(), StandardCharsets.UTF_8);
                    List<String> providers = services.lines()
                            .map(line -> line.replaceAll("#.*", "").strip())
                            .filter(line -> !line.isEmpty())
                            .toList();
                    if (!providers.isEmpty()) {
                        descriptor.provides(path.substring("META-INF/services/".length()), providers);
                    }
                }
            }
        }
        ModuleReference module = new ModuleReference(descriptor.build(), jar.toUri()) {
            @Override
            public ModuleReader open() {
                // Only the JDK's own class loaders read modules through this.
                throw new UnsupportedOperationException();
            }
        };
        ModuleFinder finder = new ModuleFinder() {
            @Override
            public Optional<ModuleReference> find(String wanted) {
                return wanted.equals(name) ? Optional.of(module) : Optional.empty();
            }

            @Override
            public Set<ModuleReference> findAll() {
                return Set.of(module);
            }
        };
        Configuration configuration = parent.configuration().resolve(finder, ModuleFinder.of(), Set.of(name));
        return parent.defineModules(configuration, _ -> this);
    }

    /** Classes and resources of a named module are asked for by module name; there is one module per loader. */
    @Override
    protected @Nullable Class<?> findClass(String moduleName, String name) {
        return findOwnClass(name);
    }

    @Override
    protected @Nullable URL findResource(String moduleName, String name) {
        return findResource(name);
    }

    public static boolean isModFirst(String name) {
        int end = name.lastIndexOf('/');
        return name.startsWith("kotlin/") || name.startsWith("kotlinx/")
                || end > 0 && ownPackages.contains(name.substring(0, end));
    }

    @Override
    protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
        Class<?> kotlin = isModFirst(name.replace('.', '/')) ? findModClass(name) : null;
        return kotlin != null ? kotlin
                : ScopedValue.where(SharedClassLoader.MOD_LOOKUP, true).call(() -> super.loadClass(name, resolve));
    }

    /** Then the other loaded mods' own resources, which a framework with one class loader for all mods shows too. */
    @Override
    public @Nullable URL getResource(String name) {
        URL kotlin = isModFirst(name) ? findModResource(name) : null;
        if (kotlin != null) {
            return kotlin;
        }
        URL found = ScopedValue.where(SharedClassLoader.MOD_LOOKUP, true).call(() -> super.getResource(name));
        return found != null ? found : findModResource(name);
    }

    private @Nullable URL findModResource(String name) {
        URL found = findResource(name);
        for (Mod mod : mods) {
            if (found == null && mod.classLoader != this) {
                found = mod.classLoader.findResource(name);
            }
        }
        for (URLClassLoader loader : inherited) {
            if (found == null) {
                found = loader.findResource(name);
            }
        }
        return found;
    }

    @Override
    public Enumeration<URL> getResources(String name) throws IOException {
        List<URL> found = Collections.list(
                ScopedValue.where(SharedClassLoader.MOD_LOOKUP, true).call(() -> super.getResources(name)));
        for (Mod mod : mods) {
            if (mod.classLoader != this) {
                found.addAll(Collections.list(mod.classLoader.findResources(name)));
            }
        }
        for (URLClassLoader loader : inherited) {
            found.addAll(Collections.list(loader.findResources(name)));
        }
        return Collections.enumeration(found);
    }

    /**
     * Also closes the jar files that reading this loader's {@code jar:} URLs opened. The JDK keeps one per path for
     * good, and it would hand a rebuilt jar's next load the old content.
     */
    @Override
    public void close() throws IOException {
        for (URL url : getURLs()) {
            try {
                if (URI.create("jar:" + url + "!/").toURL().openConnection() instanceof JarURLConnection connection) {
                    connection.getJarFile().close();
                }
            } catch (IOException _) {
            }
        }
        ownPackages.removeAll(own);
        super.close();
    }

    @Override
    protected Class<?> findClass(String name) throws ClassNotFoundException {
        Class<?> found = findModClass(name);
        if (found == null) {
            throw new ClassNotFoundException(name);
        }
        return found;
    }

    private @Nullable Class<?> findModClass(String name) {
        Class<?> found = findOwnClass(name);
        for (Mod mod : mods) {
            if (found == null && mod.classLoader != this) {
                found = mod.classLoader.findOwnClass(name);
            }
        }
        return found != null ? found : findInherited(inherited, name);
    }

    /** A class of the resident mods an earlier ModLoader loaded, null when they have none by that name. */
    static @Nullable Class<?> findInherited(List<URLClassLoader> inherited, String name) {
        for (URLClassLoader loader : inherited) {
            if (loader.findResource(name.replace('.', '/') + ".class") != null) {
                try {
                    return loader.loadClass(name);
                } catch (ClassNotFoundException _) {
                }
            }
        }
        return null;
    }

    /** A class from the jars of this mod, null when they have none by that name. */
    @Nullable Class<?> findOwnClass(String name) {
        URL resource = findResource(name.replace('.', '/') + ".class");
        if (resource == null) {
            return null;
        }
        synchronized (getClassLoadingLock(name)) {
            Class<?> loaded = findLoadedClass(name);
            if (loaded != null) {
                return loaded;
            }
            try (InputStream in = resource.openStream()) {
                byte[] bytes = mixins.rewrite(this, file.adapt(this, in.readAllBytes()));
                CodeSource source = new CodeSource(jar.toUri().toURL(), (Certificate[]) null);
                return defineClass(name, bytes, 0, bytes.length, source);
            } catch (IOException e) {
                throw new UncheckedIOException(e);
            }
        }
    }
}

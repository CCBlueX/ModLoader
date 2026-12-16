package net.ccbluex.modloader.fabric;

import com.google.gson.JsonParser;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.Reader;
import java.io.UncheckedIOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.function.UnaryOperator;
import java.util.jar.JarEntry;
import java.util.jar.JarFile;
import net.ccbluex.modloader.Framework;
import net.ccbluex.modloader.Instance;
import net.ccbluex.modloader.Jvm;
import net.ccbluex.modloader.ModFile;
import net.ccbluex.modloader.Progress;
import net.fabricmc.loader.api.FabricLoader;
import net.fabricmc.loader.impl.FabricLoaderImpl;
import net.fabricmc.loader.impl.launch.FabricLauncher;
import net.fabricmc.loader.impl.launch.FabricLauncherBase;
import org.jspecify.annotations.Nullable;

/**
 * @agent claude-fable-5-2
 * @agent claude-opus-5-5
 * @agent gemini-4-neon
 * @agent deepseek-v4.1-flash
 * @agent qwen-4-max
 */
public final class Fabric implements Framework {

    @Override
    public String name() {
        return "Fabric";
    }

    @Override
    public boolean isPresent() {
        // Quilt Loader ships Fabric Loader's classes, but its own class loader and mod list.
        return Framework.hasClass("net.fabricmc.loader.impl.launch.knot.Knot")
                && !Framework.hasClass("org.quiltmc.loader.api.QuiltLoader");
    }

    @Override
    public boolean hasStartedGame() {
        return isPresent() && FabricLauncherBase.getLauncher() != null && !isBroughtIn();
    }

    @Override
    public boolean isLoaded(String id) {
        return FabricLauncherBase.getLauncher() != null && FabricLoader.getInstance().isModLoaded(id);
    }

    /**
     * Knot's bytes with access wideners and its entrypoint patches applied, as its Mixin got them. Fabric brought
     * in runs no Mixin over the game's classes. Another launcher has its own steps before Mixin, which ModLoader
     * cannot repeat, and may refuse the bytes.
     */
    @Override
    public byte @Nullable [] preMixinClass(String name) {
        if (!isKnot()) {
            return null;
        }
        try {
            return FabricLauncherBase.getLauncher().getClassByteArray(name, true);
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        }
    }

    /**
     * Without Knot the game's mixins cannot run again over the classes as they were, so an injection at a call that a
     * game mixin already wrapped finds nothing there: it is left out rather than refusing the mod.
     */
    @Override
    public boolean isStrict() {
        return hasStartedGame() && isKnot();
    }

    private static boolean isKnot() {
        return FabricLauncherBase.getLauncher() instanceof net.fabricmc.loader.impl.launch.knot.Knot;
    }

    /** Without Knot the libraries Fabric's mods use are the game's own, which have no parent to share. */
    @Override
    public void share(UnaryOperator<ClassLoader> parent) {
        if (hasStartedGame()) {
            Knot.share(parent);
        }
    }

    /** Fabric Loader, Fabric API with its modules, and Fabric Language Kotlin. */
    @Override
    public boolean bringsIn(String id) {
        return id.equals("fabricloader") || id.equals("fabric") || id.startsWith("fabric-");
    }

    /**
     * For mods that depend on Fabric Loader, its API or its Kotlin: puts Fabric Loader on the game's class path,
     * starts it, and returns Fabric Language Kotlin when a mod depends on it and the Fabric API modules the mods use.
     */
    @Override
    public @Nullable List<Path> bringIn(List<ModFile> mods) throws IOException {
        Set<String> needed = new HashSet<>();
        mods.forEach(mod -> needed.addAll(mod.dependencies()));
        boolean hasFabricDependency = needed.stream().anyMatch(this::bringsIn);
        // Quilt runs Fabric mods itself.
        if (!hasFabricDependency || Framework.hasClass("org.quiltmc.loader.api.QuiltLoader")) {
            return null;
        }
        if (!isPresent() && Framework.hasClass("net.fabricmc.loader.api.FabricLoader")) {
            throw new IllegalStateException("the game runs its Fabric mods through a layer of its own, such as "
                    + "Sinytra Connector or Fabricated, beside which Fabric Loader cannot start");
        }
        try {
            String version = Instance.version();
            Path directory = Instance.directory();
            // Everything is fetched before anything changes in the game.
            Path own = Instance.ownDirectory();
            Path cache = (own == null ? directory.resolve(".modloader") : own).resolve(version);
            Downloads downloads = new Downloads(cache, version);
            List<Path> loader = downloads.fabricLoader();
            List<Path> jars = new ArrayList<>();
            if (needed.contains("fabric-language-kotlin")) {
                jars.add(downloads.modrinth("fabric-language-kotlin", "Fabric Language Kotlin"));
            }
            Path api = downloads.modrinth("fabric-api", "Fabric API");
            jars.addAll(new FabricApi(api, cache.resolve("fabric-api"))
                    .used(mods.stream().map(mod -> mod.path).toList(), needed));
            // Fabric Loader comes in once; the next mods, or the same after a failed load, still need their modules.
            if (!isPresent()) {
                Progress.report("Bringing Fabric into the game");
                appendToClassPath(loader);
                RunningInstance.start(loader.getFirst(), version, directory, own);
            }
            if (needed.contains("fabric-api") && !isLoaded("fabric-api")) {
                RunningInstance.standIn(api, "fabric-api", apiVersion(api), "Fabric API");
            }
            return jars;
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }

    /** Puts Fabric Loader, the first of the jars, and the libraries the game lacks on its class path for good. */
    private void appendToClassPath(List<Path> loader) throws IOException {
        for (Path jar : loader) {
            boolean add;
            try (JarFile file = new JarFile(jar.toFile())) {
                // A library the game has already, such as the Mixin of NeoForge, stays the game's.
                add = jar == loader.getFirst() || !hasClassOf(file);
            }
            if (add) {
                Jvm.appendToSystemClassLoaderSearch(jar.toString());
            }
        }
        if (!isPresent()) {
            throw new IllegalStateException("the game's class loader does not reach Fabric Loader on the class path");
        }
    }

    private static String apiVersion(Path api) throws IOException {
        try (JarFile file = new JarFile(api.toFile());
                Reader reader = new InputStreamReader(
                        file.getInputStream(file.getEntry("fabric.mod.json")), StandardCharsets.UTF_8)) {
            return JsonParser.parseReader(reader).getAsJsonObject().get("version").getAsString();
        }
    }

    /** Whether the game has the first class of the jar. */
    private static boolean hasClassOf(JarFile jar) {
        return jar.stream()
                .map(JarEntry::getName)
                .filter(name -> name.endsWith(".class")
                        && !name.startsWith("META-INF/")
                        && !name.equals("module-info.class"))
                .findFirst()
                .map(name -> name.substring(0, name.length() - ".class".length()).replace('/', '.'))
                .map(Framework::hasClass)
                .orElse(true);
    }

    /**
     * Whether the game runs Fabric through a layer of its own: the Fabric Loader API is there, but the loader is a
     * class of the layer, with its own entrypoints, and no Knot.
     */
    static boolean isOwnLayer() {
        return !Framework.hasClass("org.quiltmc.loader.api.QuiltLoader")
                && FabricLoader.getInstance() != null
                && FabricLoader.getInstance().getClass() != FabricLoaderImpl.class;
    }

    /** Whether ModLoader started Fabric Loader in this game, rather than Knot at the game's start. */
    static boolean isBroughtIn() {
        // By name: a newer ModLoader has its own copy of the class.
        FabricLauncher launcher = FabricLauncherBase.getLauncher();
        return launcher != null && launcher.getClass().getName().equals(RunningInstance.class.getName());
    }

    @Override
    public @Nullable ModFile read(Path jar) throws IOException {
        try (JarFile file = new JarFile(jar.toFile())) {
            JarEntry metadata = file.getJarEntry("fabric.mod.json");
            if (metadata == null) {
                return null;
            }
            try (Reader reader = new InputStreamReader(file.getInputStream(metadata), StandardCharsets.UTF_8)) {
                return new FabricMod(this, jar, JsonParser.parseReader(reader).getAsJsonObject());
            }
        }
    }
}

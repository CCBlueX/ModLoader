package net.ccbluex.modloader;

import java.io.IOException;
import java.io.UncheckedIOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.ServiceLoader;
import net.ccbluex.modloader.api.LoadedMod;
import net.ccbluex.modloader.api.RuntimeMod;
import org.jspecify.annotations.Nullable;

/**
 * @agent claude-fable-5-2
 * @agent claude-opus-5-5
 * @agent gemini-4-neon
 */
final class Mod implements LoadedMod {

    final ModFile file;
    final ModClassLoader classLoader;
    /** The mods that came in this one's jar and go with it. */
    final List<Mod> bundled = new ArrayList<>();
    /** Mods paired via {@link #manage(String)} that unload atomically with this mod. */
    final List<Mod> managed = new ArrayList<>();
    /** Temporary nested jars extracted for this mod, deleted on close. */
    final List<Path> extracted = new ArrayList<>();
    /** Whether the mod stays until the game exits once loaded, see {@link ModLoader#RESIDENT}. */
    final boolean isResident;
    /** The resident mods that came in this one's jar and stay when it goes. */
    final List<Mod> residents = new ArrayList<>();
    private final ModLoader loader;
    private @Nullable Mod manager;
    private List<RuntimeMod> entrypoints = List.of();
    private boolean isStartedByFramework;
    private boolean isUnloaded;

    Mod(ModLoader loader, ModFile file, ModClassLoader classLoader, boolean isResident) {
        this.loader = loader;
        this.file = file;
        this.classLoader = classLoader;
        this.isResident = isResident;
    }

    @Override
    public String id() {
        return file.id;
    }

    @Override
    public void manage(String id) {
        Mod target = loader.mod(id);
        if (target != null && target != this && !managed.contains(target)) {
            managed.add(target);
            target.manager = this;
        }
    }

    /** The managing mod when another mod owns this one's lifecycle, else this mod. */
    Mod root() {
        return manager != null && !manager.isUnloaded ? manager.root() : this;
    }

    /**
     * Runs the framework's entrypoints, before any class of the mod loads: a framework may still turn the mod into
     * a module, which no loaded class allows.
     *
     * @return what the entrypoints had to leave out, for the person loading the mod
     */
    List<String> startInFramework() throws ReflectiveOperationException {
        List<String> leftOut = new ArrayList<>();
        if (file.framework.isPresent()) {
            isStartedByFramework = file.hasEntrypoints();
            try {
                file.start(classLoader);
            } catch (RuntimeException e) {
                if (file.framework.hasStartedGame()) {
                    throw e;
                }
                // A framework brought in later never had its start, which its entrypoints may need.
                e.printStackTrace();
                leftOut.add(ModLoader.describe(e));
                for (Throwable other : e.getSuppressed()) {
                    leftOut.add(ModLoader.describe(other));
                }
            }
        }
        return leftOut;
    }

    /** Runs the mod's RuntimeMods, once the framework entrypoints of every mod of the load have run. */
    void start() {
        List<ServiceLoader.Provider<RuntimeMod>> providers = ServiceLoader.load(RuntimeMod.class, classLoader).stream()
                .filter(provider -> provider.type().getClassLoader() == classLoader)
                .toList();
        if (!file.framework.isPresent() && file.hasEntrypoints() && providers.isEmpty()
                && file.mixinConfigs().isEmpty()) {
            throw new IllegalStateException("built for " + file.framework.name()
                    + ", which this game does not have, and has no RuntimeMod entrypoint or mixins");
        }
        entrypoints = providers.stream().map(ServiceLoader.Provider::get).toList();
        entrypoints.forEach(entrypoint -> entrypoint.load(this));
    }

    /** What a framework entrypoint registered with the game stays there, so only a RuntimeMod (or its manager) can undo it. */
    boolean canUnload() {
        return (!isStartedByFramework || !entrypoints.isEmpty() || manager != null)
                && managed.stream().allMatch(Mod::canUnload)
                && bundled.stream().allMatch(Mod::canUnload);
    }

    @Override
    public void unload() {
        Mod top = root();
        if (top.isUnloaded) {
            return;
        }
        List<Mod> roots = loader.withDependents(top);
        roots.forEach(loader::checkUnload);
        List<Mod> going = new ArrayList<>();
        // The mods that need this one stop first.
        roots.reversed().forEach(mod -> mod.collect(going));
        // Before the mods leave the loader: their unload may still load classes from managed and bundled mods.
        going.forEach(mod -> {
            if (!mod.isBundledIn(going)) {
                Progress.report("Stopping " + mod.id());
            }
            mod.entrypoints.forEach(RuntimeMod::unload);
        });
        loader.finishUnload(going);
    }

    /** Whether one of {@code mods} brought this mod in its jar: a library more often than a mod anyone knows. */
    boolean isBundledIn(List<Mod> mods) {
        return mods.stream().anyMatch(other -> other.bundled.contains(this) || other.residents.contains(this));
    }

    /** This mod, the mods it manages, and the ones bundled with them, once. */
    private void collect(List<Mod> going) {
        if (!isUnloaded) {
            isUnloaded = true;
            going.add(this);
            managed.forEach(mod -> mod.collect(going));
            bundled.forEach(mod -> mod.collect(going));
        }
    }

    /** Ids of the resident mods that came in the jars of this mod and the ones it manages or bundles. */
    void collectResidents(List<String> ids) {
        residents.forEach(mod -> ids.add(mod.id()));
        managed.forEach(mod -> mod.collectResidents(ids));
        bundled.forEach(mod -> mod.collectResidents(ids));
    }

    /** Whether {@code id} is this mod, one it manages or one bundled with them. */
    boolean holds(String id) {
        return id.equals(file.id) || managed.stream().anyMatch(mod -> mod.holds(id))
                || bundled.stream().anyMatch(mod -> mod.holds(id));
    }

    void close() {
        if (file.framework.isPresent()) {
            file.stop();
        }
        Jvm.unregisterNatives(classLoader);
        Natives.unloadLibraries(classLoader);
        Jvm.releaseGlobalRefs(classLoader);
        try {
            classLoader.close();
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        } finally {
            entrypoints = List.of();
            bundled.clear();
            residents.clear();
            managed.clear();
            manager = null;
            for (Path temp : extracted) {
                try {
                    Files.deleteIfExists(temp);
                } catch (IOException _) {
                }
            }
            extracted.clear();
        }
    }
}

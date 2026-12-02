package net.ccbluex.modloader.fabric;

import java.io.IOException;
import java.io.InputStream;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.nio.file.Path;
import java.util.Collection;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.atomic.AtomicReference;
import java.util.jar.JarFile;
import net.fabricmc.loader.api.LanguageAdapter;
import net.fabricmc.loader.impl.FabricLoaderImpl;
import net.fabricmc.loader.impl.ModContainerImpl;
import net.fabricmc.loader.impl.discovery.ModCandidateImpl;
import net.fabricmc.loader.impl.game.GameProvider.BuiltinMod;
import net.fabricmc.loader.impl.metadata.DependencyOverrides;
import net.fabricmc.loader.impl.metadata.EntrypointMetadata;
import net.fabricmc.loader.impl.metadata.LoaderModMetadata;
import net.fabricmc.loader.impl.metadata.ModMetadataParser;
import net.fabricmc.loader.impl.metadata.ParseMetadataException;
import net.fabricmc.loader.impl.metadata.VersionOverrides;

/**
 * Fabric Loader's list of mods, which a mod asks for its own container, version and files, and its entrypoints,
 * which mods ask for the entrypoints of a key. The loader fills both at startup and has no way in afterwards, so
 * this goes through its private members; a loader that renames them fails the load with the name it misses. A
 * loader that extends Fabric Loader's can have fields of its own by the same names, and a map of the containers by
 * id it builds once.
 *
 * @agent claude-fable-5-2
 * @agent claude-opus-5-5
 */
final class ModContainers {

    private ModContainers() {
    }

    /** Adds the mod and every entrypoint it declares, created from {@code classes}. */
    static void add(Path jar, ClassLoader classes) throws ReflectiveOperationException, IOException {
        FabricLoaderImpl loader = FabricLoaderImpl.INSTANCE;
        LoaderModMetadata metadata;
        try (JarFile file = new JarFile(jar.toFile());
                InputStream in = file.getInputStream(file.getEntry("fabric.mod.json"))) {
            metadata = ModMetadataParser.parseMetadata(in, jar.toString(), List.of(), new VersionOverrides(),
                    new DependencyOverrides(loader.getConfigDir()), loader.isDevelopmentEnvironment());
        } catch (ParseMetadataException e) {
            throw new IllegalArgumentException(e.getMessage(), e);
        }
        Method createPlain = ModCandidateImpl.class.getDeclaredMethod(
                "createPlain", List.class, LoaderModMetadata.class, boolean.class, Collection.class);
        createPlain.setAccessible(true);
        addMod(createPlain.invoke(null, List.of(jar), metadata, false, List.of()));

        Object container = loader.getModContainer(metadata.getId()).orElseThrow();
        Object storage = field("entrypointStorage").get(loader);
        Method addEntrypoint = storage.getClass().getDeclaredMethod(
                "add", ModContainerImpl.class, String.class, EntrypointMetadata.class, Map.class);
        addEntrypoint.setAccessible(true);
        // Fabric's Java and Kotlin adapters would go through Knot; other languages still do.
        @SuppressWarnings("unchecked")
        Map<String, LanguageAdapter> adapters =
                new HashMap<>((Map<String, LanguageAdapter>) field("adapterMap").get(loader));
        adapters.put("default", new ClassLoaderAdapter(classes, false));
        adapters.put("kotlin", new ClassLoaderAdapter(classes, true));
        for (String key : metadata.getEntrypointKeys()) {
            for (EntrypointMetadata entrypoint : metadata.getEntrypoints(key)) {
                addEntrypoint.invoke(storage, container, key, entrypoint, adapters);
            }
        }
    }

    /** Adds a mod of the game or the JVM, which has no jar of its own. */
    static void add(BuiltinMod mod) throws ReflectiveOperationException {
        Method createBuiltin = ModCandidateImpl.class.getDeclaredMethod(
                "createBuiltin", BuiltinMod.class, VersionOverrides.class, DependencyOverrides.class);
        createBuiltin.setAccessible(true);
        addMod(createBuiltin.invoke(null, mod, new VersionOverrides(),
                new DependencyOverrides(FabricLoaderImpl.INSTANCE.getConfigDir())));
    }

    private static void addMod(Object candidate) throws ReflectiveOperationException {
        // The loader's own, which fills the fields remove() empties again.
        Method addMod = null;
        for (Class<?> type = FabricLoaderImpl.INSTANCE.getClass(); addMod == null; type = type.getSuperclass()) {
            try {
                addMod = type.getDeclaredMethod("addMod", ModCandidateImpl.class);
            } catch (NoSuchMethodException e) {
                if (type == FabricLoaderImpl.class) {
                    throw e;
                }
            }
        }
        addMod.setAccessible(true);
        addMod.invoke(FabricLoaderImpl.INSTANCE, candidate);
        rebuildContainerMap();
    }

    private static void rebuildContainerMap() throws ReflectiveOperationException {
        Class<?> type = FabricLoaderImpl.INSTANCE.getClass();
        Field cached;
        Method build;
        try {
            cached = type.getDeclaredField("modContainerMap");
            build = type.getDeclaredMethod("buildModContainerMap");
        } catch (NoSuchFieldException | NoSuchMethodException _) {
            return;
        }
        cached.setAccessible(true);
        build.setAccessible(true);
        @SuppressWarnings("unchecked")
        AtomicReference<Object> map = (AtomicReference<Object>) cached.get(FabricLoaderImpl.INSTANCE);
        map.set(build.invoke(FabricLoaderImpl.INSTANCE));
    }

    static void remove(String id) {
        try {
            FabricLoaderImpl loader = FabricLoaderImpl.INSTANCE;
            Map<?, ?> byId = (Map<?, ?>) field("modMap").get(loader);
            Field all = field("mods");
            Object container = byId.get(id);
            if (container == null) {
                return;
            }
            // The map also has the container under every id the mod provides.
            byId.values().removeIf(other -> other == container);
            ((List<?>) all.get(loader)).remove(container);

            Object storage = field("entrypointStorage").get(loader);
            Field byKey = storage.getClass().getDeclaredField("entryMap");
            byKey.setAccessible(true);
            Method owner = Class
                    .forName(storage.getClass().getName() + "$Entry", false, storage.getClass().getClassLoader())
                    .getDeclaredMethod("getModContainer");
            owner.setAccessible(true);
            @SuppressWarnings("unchecked")
            Map<?, ? extends List<?>> entries = (Map<?, ? extends List<?>>) byKey.get(storage);
            for (List<?> entrypoints : entries.values()) {
                for (Object entrypoint : List.copyOf(entrypoints)) {
                    if (owner.invoke(entrypoint) == container) {
                        entrypoints.remove(entrypoint);
                    }
                }
            }
            // A key without entries counts as one some mod has.
            entries.values().removeIf(List::isEmpty);
            rebuildContainerMap();
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }

    /** The loader's own field of that name, else Fabric Loader's. */
    private static Field field(String name) throws NoSuchFieldException {
        for (Class<?> type = FabricLoaderImpl.INSTANCE.getClass(); type != Object.class; type = type.getSuperclass()) {
            try {
                Field field = type.getDeclaredField(name);
                field.setAccessible(true);
                return field;
            } catch (NoSuchFieldException _) {
            }
        }
        throw new NoSuchFieldException(name);
    }
}

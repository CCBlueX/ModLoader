package net.ccbluex.modloader;

import java.lang.invoke.MethodHandles;
import java.lang.ref.Cleaner;
import java.lang.ref.Reference;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.ServiceLoader;
import java.util.Set;
import java.util.concurrent.ThreadPoolExecutor;
import org.jspecify.annotations.Nullable;

/**
 * Unloads native libraries owned by a {@link ModClassLoader} and clears JVM-wide references (shutdown hooks,
 * thread context class loaders, and {@link ThreadLocal} entries) that would otherwise keep the loader alive.
 *
 * @agent gemini-4-neon
 * @agent claude-opus-5-5
 */
final class Natives {

    /** @agent gemini-4-neon */
    private record UnloaderRef(String name, Cleaner.Cleanable cleanable) {
    }

    private Natives() {
    }

    /**
     * Invokes each library's {@link Cleaner.Cleanable} in reverse registration order after pinning libraries whose
     * unmap crashes process exit.
     */
    @SuppressWarnings("unchecked")
    static void unloadLibraries(ClassLoader loader) {
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();
            Class<?> nativeLibsClass = Class.forName("jdk.internal.loader.NativeLibraries");
            Object nativeLibs = MethodHandles.privateLookupIn(ClassLoader.class, lookup)
                    .findGetter(ClassLoader.class, "libraries", nativeLibsClass)
                    .invoke(loader);
            if (nativeLibs == null) {
                return;
            }
            Map<String, Object> loaded = (Map<String, Object>) MethodHandles.privateLookupIn(nativeLibsClass, lookup)
                    .findGetter(nativeLibsClass, "libraries", Map.class)
                    .invoke(nativeLibs);
            if (loaded == null || loaded.isEmpty()) {
                return;
            }
            Set<String> names = Set.copyOf(loaded.keySet());
            for (String path : names) {
                if (shouldPin(path)) {
                    Jvm.pinNativeLibrary(path);
                }
            }
            Set<String> cleaned = cleanNativeUnloaders(names);
            loaded.clear();
            if (cleaned.size() < names.size()) {
                Set<String> globalNames = globalLoadedLibraryNames(nativeLibsClass);
                if (globalNames != null) {
                    for (String name : names) {
                        if (!cleaned.contains(name)) {
                            globalNames.remove(name);
                        }
                    }
                }
            }
        } catch (Throwable e) {
            System.err.println("[ModLoader] native library unload failed: " + e);
            e.printStackTrace();
        }
    }

    @SuppressWarnings("unchecked")
    static void removeShutdownHooks(Set<ClassLoader> loaders) {
        if (loaders.isEmpty()) {
            return;
        }
        try {
            Class<?> hooksClass = Class.forName("java.lang.ApplicationShutdownHooks");
            Field hooksField = hooksClass.getDeclaredField("hooks");
            hooksField.setAccessible(true);
            synchronized (hooksClass) {
                IdentityHashMap<Thread, Thread> hooks = (IdentityHashMap<Thread, Thread>) hooksField.get(null);
                if (hooks == null || hooks.isEmpty()) {
                    return;
                }
                List<Thread> remove = new ArrayList<>();
                for (Thread hook : hooks.keySet()) {
                    if (threadBelongsTo(hook, loaders)) {
                        remove.add(hook);
                    }
                }
                for (Thread hook : remove) {
                    hooks.remove(hook);
                }
            }
        } catch (Throwable e) {
            System.err.println("[ModLoader] shutdown hook cleanup failed: " + e);
        }
    }

    static void cleanThreads(Set<ClassLoader> loaders, @Nullable ClassLoader fallback) {
        if (loaders.isEmpty()) {
            return;
        }
        try {
            Field threadLocalsField = Thread.class.getDeclaredField("threadLocals");
            threadLocalsField.setAccessible(true);
            Field inheritableField = Thread.class.getDeclaredField("inheritableThreadLocals");
            inheritableField.setAccessible(true);
            Class<?> mapClass = Class.forName("java.lang.ThreadLocal$ThreadLocalMap");
            Field tableField = mapClass.getDeclaredField("table");
            tableField.setAccessible(true);
            Class<?> entryClass = Class.forName("java.lang.ThreadLocal$ThreadLocalMap$Entry");
            Field valueField = entryClass.getDeclaredField("value");
            valueField.setAccessible(true);

            Thread self = Thread.currentThread();
            List<Thread> modThreads = new ArrayList<>();
            for (Thread thread : allThreads()) {
                if (loaders.contains(thread.getContextClassLoader())) {
                    thread.setContextClassLoader(fallback);
                }
                clearThreadLocalMap(threadLocalsField.get(thread), tableField, valueField, loaders);
                clearThreadLocalMap(inheritableField.get(thread), tableField, valueField, loaders);
                if (thread != self && threadCodeBelongsTo(thread, loaders)) {
                    thread.interrupt();
                    modThreads.add(thread);
                }
            }
            long deadline = System.nanoTime() + 500_000_000L;
            for (Thread thread : modThreads) {
                long remaining = (deadline - System.nanoTime()) / 1_000_000L;
                if (remaining <= 0) {
                    break;
                }
                try {
                    thread.join(remaining);
                } catch (InterruptedException _) {
                    Thread.currentThread().interrupt();
                    break;
                }
            }
            cleanAwt(loaders, fallback);
        } catch (Throwable e) {
            System.err.println("[ModLoader] thread cleanup failed: " + e);
        }
    }

    /** Clears game-loader coroutine dispatchers and kotlin-reflect caches that retain unloading mods. */
    static void cleanKotlin(Set<ClassLoader> loaders) {
        if (loaders.isEmpty()) {
            return;
        }
        for (Class<?> loaded : Jvm.loadedClasses()) {
            if (loaders.contains(loaded.getClassLoader())) {
                continue;
            }
            String name = loaded.getName();
            if (name.equals("kotlinx.coroutines.internal.MainDispatcherLoader")) {
                try {
                    Field dispatcherField = loaded.getDeclaredField("dispatcher");
                    dispatcherField.setAccessible(true);
                    Object current = dispatcherField.get(null);
                    if (current != null && belongsToLoader(current, loaders)) {
                        Class<?> missingClass = Class.forName(
                                "kotlinx.coroutines.internal.MissingMainCoroutineDispatcher",
                                false,
                                loaded.getClassLoader());
                        Constructor<?> ctor = missingClass.getDeclaredConstructor(Throwable.class, String.class);
                        ctor.setAccessible(true);
                        Object missing = ctor.newInstance(null, "Mod unloaded");
                        putStaticFinal(dispatcherField, missing);
                    }
                } catch (Throwable e) {
                    System.err.println("[ModLoader] coroutine dispatcher cleanup failed: " + e);
                }
            } else if (name.equals("kotlin.reflect.jvm.internal.CachesKt")) {
                clearKotlinReflectCaches(loaded, loaders);
            } else if (name.equals("kotlin.reflect.jvm.internal.ModuleByClassLoaderKt")) {
                try {
                    loaded.getMethod("clearModuleByClassLoaderCache").invoke(null);
                } catch (Throwable _) {
                }
            }
        }
        clearModClassValues(loaders);
    }

    /**
     * {@code CachesKt.clearCaches()} only swaps the {@code ClassValue} field, leaving stale {@code Entry} objects
     * and their {@code SoftReference} caches pinned in non-mod {@code classValueMap.cacheArray}s.
     */
    private static void clearKotlinReflectCaches(Class<?> cachesKt, Set<ClassLoader> loaders) {
        try {
            List<ClassValue<?>> caches = new ArrayList<>();
            for (Field f : cachesKt.getDeclaredFields()) {
                if (!Modifier.isStatic(f.getModifiers())) {
                    continue;
                }
                f.setAccessible(true);
                Object holder = f.get(null);
                if (holder == null) {
                    continue;
                }
                for (Field hf : holder.getClass().getDeclaredFields()) {
                    if (!Modifier.isStatic(hf.getModifiers()) && ClassValue.class.isAssignableFrom(hf.getType())) {
                        hf.setAccessible(true);
                        if (hf.get(holder) instanceof ClassValue<?> cv) {
                            caches.add(cv);
                        }
                    }
                }
            }
            if (!caches.isEmpty()) {
                Field mapField = Class.class.getDeclaredField("classValueMap");
                mapField.setAccessible(true);
                for (Class<?> type : Jvm.loadedClasses()) {
                    if (!loaders.contains(type.getClassLoader()) && mapField.get(type) != null) {
                        for (ClassValue<?> cv : caches) {
                            cv.remove(type);
                        }
                    }
                }
            }
            cachesKt.getMethod("clearCaches").invoke(null);
        } catch (Throwable e) {
            System.err.println("[ModLoader] kotlin-reflect cache cleanup failed: " + e);
        }
    }

    private static void clearModClassValues(Set<ClassLoader> loaders) {
        try {
            Field mapField = Class.class.getDeclaredField("classValueMap");
            mapField.setAccessible(true);
            Class<?> mapClass = Class.forName("java.lang.ClassValue$ClassValueMap");
            Field cacheField = mapClass.getDeclaredField("cacheArray");
            cacheField.setAccessible(true);
            Class<?> entryClass = Class.forName("java.lang.ClassValue$Entry");
            Method classValueOrNull = entryClass.getDeclaredMethod("classValueOrNull");
            classValueOrNull.setAccessible(true);

            for (Class<?> type : Jvm.loadedClasses()) {
                if (loaders.contains(type.getClassLoader())) {
                    continue;
                }
                Object map = mapField.get(type);
                if (map == null) {
                    continue;
                }
                Object[] entries = (Object[]) cacheField.get(map);
                if (entries == null) {
                    continue;
                }
                for (Object entry : entries) {
                    if (entry != null && classValueOrNull.invoke(entry) instanceof ClassValue<?> cv
                            && belongsToLoader(cv, loaders)) {
                        cv.remove(type);
                    }
                }
            }
        } catch (Throwable _) {
        }
    }

    /**
     * Loads a mod's {@code MainDispatcherFactory} via {@code modLoader} instead of the game's loader so HotSpot's
     * SystemDictionary does not pin the mod permanently. Also where coroutines come from a mod that stays, such as
     * the Fabric Kotlin of a game Fabric was brought into: {@link #cleanKotlin} left it the missing dispatcher.
     */
    static void refreshMainDispatcher(ModClassLoader modLoader) {
        if (modLoader.findResource("META-INF/services/kotlinx.coroutines.internal.MainDispatcherFactory") == null) {
            return;
        }
        try {
            Class<?> factoryClass = Class.forName(
                    "kotlinx.coroutines.internal.MainDispatcherFactory", false, modLoader);
            Class<?> loaderClass = Class.forName(
                    "kotlinx.coroutines.internal.MainDispatcherLoader", true, factoryClass.getClassLoader());
            Field dispatcherField = loaderClass.getDeclaredField("dispatcher");
            dispatcherField.setAccessible(true);
            Object current = dispatcherField.get(null);
            if (current != null && !current.getClass().getName()
                    .equals("kotlinx.coroutines.internal.MissingMainCoroutineDispatcher")) {
                return;
            }
            List<Object> factories = new ArrayList<>();
            for (Object factory : ServiceLoader.load(factoryClass, modLoader)) {
                if (factory != null) {
                    factories.add(factory);
                }
            }
            if (factories.isEmpty()) {
                return;
            }
            Method priority = factoryClass.getMethod("getLoadPriority");
            Object best = null;
            int bestPriority = Integer.MIN_VALUE;
            for (Object factory : factories) {
                int p = (int) priority.invoke(factory);
                if (best == null || p > bestPriority) {
                    best = factory;
                    bestPriority = p;
                }
            }
            if (best != null) {
                Method create = factoryClass.getMethod("createDispatcher", List.class);
                Object dispatcher = create.invoke(best, factories);
                if (dispatcher != null) {
                    putStaticFinal(dispatcherField, dispatcher);
                }
            }
        } catch (Throwable e) {
            System.err.println("[ModLoader] coroutine main dispatcher setup failed: " + e);
        }
    }

    /** Shuts down and cleans {@code AutoShutdownDelegatedExecutorService} cleaners holding mod thread factories. */
    static void cleanExecutors(Set<ClassLoader> loaders) {
        if (loaders.isEmpty()) {
            return;
        }
        try {
            Class<?> factoryClass = Class.forName("jdk.internal.ref.CleanerFactory");
            Cleaner cleaner = (Cleaner) factoryClass.getMethod("cleaner").invoke(null);
            Class<?> implClass = Class.forName("jdk.internal.ref.CleanerImpl");
            Method getImpl = implClass.getDeclaredMethod("getCleanerImpl", Cleaner.class);
            getImpl.setAccessible(true);
            Object impl = getImpl.invoke(null, cleaner);
            Field activeListField = implClass.getDeclaredField("activeList");
            activeListField.setAccessible(true);
            Object activeList = activeListField.get(impl);

            Field headField = activeList.getClass().getDeclaredField("head");
            headField.setAccessible(true);
            Class<?> nodeClass = Class.forName("jdk.internal.ref.CleanerImpl$CleanableList$Node");
            Field arrField = nodeClass.getDeclaredField("arr");
            arrField.setAccessible(true);
            Field sizeField = nodeClass.getDeclaredField("size");
            sizeField.setAccessible(true);
            Field nextField = nodeClass.getDeclaredField("next");
            nextField.setAccessible(true);

            Class<?> refClass = Class.forName("jdk.internal.ref.CleanerImpl$PhantomCleanableRef");
            Field actionField = refClass.getDeclaredField("action");
            actionField.setAccessible(true);

            List<Cleaner.Cleanable> toClean = new ArrayList<>();
            List<ThreadPoolExecutor> pools = new ArrayList<>();
            synchronized (activeList) {
                Object node = headField.get(activeList);
                while (node != null) {
                    Object[] arr = (Object[]) arrField.get(node);
                    int size = sizeField.getInt(node);
                    for (int i = size - 1; i >= 0; i--) {
                        Object item = arr[i];
                        if (!refClass.isInstance(item)) {
                            continue;
                        }
                        Object action = actionField.get(item);
                        if (action == null
                                || !action.getClass().getName().contains("AutoShutdownDelegatedExecutorService")) {
                            continue;
                        }
                        for (Field f : action.getClass().getDeclaredFields()) {
                            if (Modifier.isStatic(f.getModifiers())) {
                                continue;
                            }
                            f.setAccessible(true);
                            if (f.get(action) instanceof ThreadPoolExecutor pool
                                    && belongsToLoader(pool.getThreadFactory(), loaders)) {
                                toClean.add((Cleaner.Cleanable) item);
                                pools.add(pool);
                                break;
                            }
                        }
                    }
                    node = nextField.get(node);
                }
            }
            for (ThreadPoolExecutor pool : pools) {
                pool.shutdownNow();
            }
            for (Cleaner.Cleanable cleanable : toClean) {
                cleanable.clean();
            }
        } catch (Throwable e) {
            System.err.println("[ModLoader] executor cleaner cleanup failed: " + e);
        }
    }

    private static void putStaticFinal(Field field, Object value) throws ReflectiveOperationException {
        Class<?> unsafeClass = Class.forName("jdk.internal.misc.Unsafe");
        Object unsafe = unsafeClass.getMethod("getUnsafe").invoke(null);
        Object base = unsafeClass.getMethod("staticFieldBase", Field.class).invoke(unsafe, field);
        long offset = (long) unsafeClass.getMethod("staticFieldOffset", Field.class).invoke(unsafe, field);
        unsafeClass.getMethod("putReference", Object.class, long.class, Object.class).invoke(unsafe, base, offset, value);
    }

    /**
     * AWT captures the caller's context class loader in AppContext and EventQueue when SwingUtilities.invokeLater
     * first initializes them (as JCEF does); reset both without loading AWT when the game never used it.
     */
    private static void cleanAwt(Set<ClassLoader> loaders, @Nullable ClassLoader fallback) {
        Class<?> appContextClass = null;
        for (Class<?> loaded : Jvm.loadedClasses()) {
            if (loaded.getName().equals("sun.awt.AppContext")) {
                appContextClass = loaded;
                break;
            }
        }
        if (appContextClass == null) {
            return;
        }
        try {
            Module desktop = appContextClass.getModule();
            Module own = Natives.class.getModule();
            Jvm.openModule(desktop, "sun.awt", own);
            Jvm.openModule(desktop, "java.awt", own);

            Field cclField = appContextClass.getDeclaredField("contextClassLoader");
            cclField.setAccessible(true);
            Field eventQueueKeyField = appContextClass.getDeclaredField("EVENT_QUEUE_KEY");
            eventQueueKeyField.setAccessible(true);
            Object eventQueueKey = eventQueueKeyField.get(null);
            Method getAppContexts = appContextClass.getDeclaredMethod("getAppContexts");
            getAppContexts.setAccessible(true);
            Method getEntry = appContextClass.getDeclaredMethod("get", Object.class);
            getEntry.setAccessible(true);

            Class<?> eventQueueClass = Class.forName("java.awt.EventQueue", false, appContextClass.getClassLoader());
            Field queueLoaderField = eventQueueClass.getDeclaredField("classLoader");
            queueLoaderField.setAccessible(true);

            Object contexts = getAppContexts.invoke(null);
            if (contexts instanceof Iterable<?> iterable) {
                for (Object context : iterable) {
                    if (context == null) {
                        continue;
                    }
                    if (loaders.contains(cclField.get(context))) {
                        cclField.set(context, fallback);
                    }
                    Object queue = getEntry.invoke(context, eventQueueKey);
                    if (queue != null && eventQueueClass.isInstance(queue)
                            && loaders.contains(queueLoaderField.get(queue))) {
                        queueLoaderField.set(queue, fallback);
                    }
                }
            }
        } catch (Throwable e) {
            System.err.println("[ModLoader] AWT cleanup failed: " + e);
        }
    }

    private static boolean shouldPin(String path) {
        String name = Path.of(path).getFileName().toString().toLowerCase(Locale.ROOT);
        // Chromium installs process-global pthread_key destructors and GObject types that SIGSEGV if unmapped.
        return name.equals("libcef.so")
                || name.equals("libcef.dll")
                || name.equals("chrome_elf.dll")
                || name.equals("chromium embedded framework");
    }

    /**
     * Walks {@code CleanerFactory.cleaner()}'s {@code activeList} newest-to-oldest (exact reverse registration
     * order) and invokes {@link Cleaner.Cleanable#clean()} on every {@code NativeLibraries$Unloader} in {@code names}.
     */
    private static Set<String> cleanNativeUnloaders(Set<String> names) throws ReflectiveOperationException {
        Class<?> factoryClass = Class.forName("jdk.internal.ref.CleanerFactory");
        Cleaner cleaner = (Cleaner) factoryClass.getMethod("cleaner").invoke(null);
        Class<?> implClass = Class.forName("jdk.internal.ref.CleanerImpl");
        Method getImpl = implClass.getDeclaredMethod("getCleanerImpl", Cleaner.class);
        getImpl.setAccessible(true);
        Object impl = getImpl.invoke(null, cleaner);
        Field activeListField = implClass.getDeclaredField("activeList");
        activeListField.setAccessible(true);
        Object activeList = activeListField.get(impl);

        Class<?> listClass = activeList.getClass();
        Field headField = listClass.getDeclaredField("head");
        headField.setAccessible(true);

        Class<?> nodeClass = Class.forName("jdk.internal.ref.CleanerImpl$CleanableList$Node");
        Field arrField = nodeClass.getDeclaredField("arr");
        arrField.setAccessible(true);
        Field sizeField = nodeClass.getDeclaredField("size");
        sizeField.setAccessible(true);
        Field nextField = nodeClass.getDeclaredField("next");
        nextField.setAccessible(true);

        Class<?> refClass = Class.forName("jdk.internal.ref.CleanerImpl$PhantomCleanableRef");
        Field actionField = refClass.getDeclaredField("action");
        actionField.setAccessible(true);

        Class<?> unloaderClass = Class.forName("jdk.internal.loader.NativeLibraries$Unloader");
        Field nameField = unloaderClass.getDeclaredField("name");
        nameField.setAccessible(true);

        List<UnloaderRef> matched = new ArrayList<>();
        synchronized (activeList) {
            Object node = headField.get(activeList);
            while (node != null) {
                Object[] arr = (Object[]) arrField.get(node);
                int size = sizeField.getInt(node);
                // CleanableList prepends new nodes at head and appends within each node: walk head->next, size-1..0.
                for (int i = size - 1; i >= 0; i--) {
                    Object item = arr[i];
                    if (refClass.isInstance(item)) {
                        Object action = actionField.get(item);
                        if (unloaderClass.isInstance(action)) {
                            String libName = (String) nameField.get(action);
                            if (libName != null && names.contains(libName)) {
                                matched.add(new UnloaderRef(libName, (Cleaner.Cleanable) item));
                            }
                        }
                    }
                }
                node = nextField.get(node);
            }
        }

        List<String> cleaned = new ArrayList<>(matched.size());
        for (UnloaderRef entry : matched) {
            try {
                entry.cleanable().clean();
                cleaned.add(entry.name());
            } catch (Throwable e) {
                System.err.println("[ModLoader] failed unloading native library " + entry.name() + ": " + e);
                e.printStackTrace();
            }
        }
        return Set.copyOf(cleaned);
    }

    /** JDK 25 keeps loadedLibraryNames on NativeLibraries; JDK 27 moved it to NativeLibraries$Holder. */
    @SuppressWarnings("unchecked")
    private static @Nullable Set<String> globalLoadedLibraryNames(Class<?> nativeLibsClass) {
        try {
            Field field = nativeLibsClass.getDeclaredField("loadedLibraryNames");
            field.setAccessible(true);
            return (Set<String>) field.get(null);
        } catch (ReflectiveOperationException _) {
            try {
                Class<?> holder = Class.forName("jdk.internal.loader.NativeLibraries$Holder");
                Field field = holder.getDeclaredField("loadedLibraryNames");
                field.setAccessible(true);
                return (Set<String>) field.get(null);
            } catch (ReflectiveOperationException _) {
                return null;
            }
        }
    }

    private static boolean threadBelongsTo(Thread thread, Set<ClassLoader> loaders) {
        return loaders.contains(thread.getContextClassLoader()) || threadCodeBelongsTo(thread, loaders);
    }

    /** True only when the Thread class itself, its Runnable task, or a subclass field belongs to {@code loaders}. */
    private static boolean threadCodeBelongsTo(Thread thread, Set<ClassLoader> loaders) {
        if (loaders.contains(thread.getClass().getClassLoader())) {
            return true;
        }
        try {
            Field holderField = Thread.class.getDeclaredField("holder");
            holderField.setAccessible(true);
            Object holder = holderField.get(thread);
            if (holder != null) {
                Field taskField = holder.getClass().getDeclaredField("task");
                taskField.setAccessible(true);
                Object task = taskField.get(holder);
                if (task != null && belongsToLoader(task, loaders)) {
                    return true;
                }
            }
        } catch (ReflectiveOperationException _) {
        }
        // Kotlin's thread { ... } creates a Thread subclass in kotlin-stdlib whose $block field holds the mod's lambda.
        for (Class<?> type = thread.getClass(); type != null && type != Thread.class; type = type.getSuperclass()) {
            try {
                for (Field field : type.getDeclaredFields()) {
                    if (!Modifier.isStatic(field.getModifiers()) && !field.getType().isPrimitive()) {
                        field.setAccessible(true);
                        Object value = field.get(thread);
                        if (value != null && belongsToLoader(value, loaders)) {
                            return true;
                        }
                    }
                }
            } catch (Throwable _) {
            }
        }
        return false;
    }

    private static void clearThreadLocalMap(@Nullable Object map, Field tableField, Field valueField,
            Set<ClassLoader> loaders) throws IllegalAccessException {
        if (map == null) {
            return;
        }
        Object[] table = (Object[]) tableField.get(map);
        if (table == null) {
            return;
        }
        for (Object entry : table) {
            if (entry instanceof Reference<?> ref) {
                Object key = ref.get();
                Object value = valueField.get(entry);
                if ((key != null && belongsToLoader(key, loaders))
                        || (value != null && belongsToLoader(value, loaders))) {
                    ref.clear();
                    valueField.set(entry, null);
                }
            }
        }
    }

    private static boolean belongsToLoader(Object object, Set<ClassLoader> loaders) {
        if (object instanceof ClassLoader loader) {
            return loaders.contains(loader);
        }
        if (object instanceof Class<?> type) {
            return loaders.contains(type.getClassLoader());
        }
        return loaders.contains(object.getClass().getClassLoader());
    }

    private static List<Thread> allThreads() {
        ThreadGroup root = Thread.currentThread().getThreadGroup();
        while (root != null && root.getParent() != null) {
            root = root.getParent();
        }
        if (root == null) {
            return List.of();
        }
        int capacity = Math.max(root.activeCount() * 2, 32);
        while (true) {
            Thread[] threads = new Thread[capacity];
            int count = root.enumerate(threads, true);
            if (count < capacity) {
                List<Thread> result = new ArrayList<>(count);
                for (int i = 0; i < count; i++) {
                    if (threads[i] != null) {
                        result.add(threads[i]);
                    }
                }
                return result;
            }
            capacity *= 2;
        }
    }
}

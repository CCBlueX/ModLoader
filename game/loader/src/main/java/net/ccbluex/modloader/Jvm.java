package net.ccbluex.modloader;

import org.jspecify.annotations.Nullable;

/**
 * Native JVMTI bridge whose methods are registered by the native agent before {@link ModLoader} starts.
 *
 * @agent gemini-4-neon
 */
public final class Jvm {

    private Jvm() {
    }

    public static native Class<?>[] loadedClasses();

    public static native void appendToSystemClassLoaderSearch(String path);

    public static native void openModule(Module module, String pkg, Module to);

    public static native void exportModule(Module module, String pkg, Module to);

    public static native boolean isModifiableClass(Class<?> type);

    public static native void redefineClasses(Class<?>[] classes, byte[][] bytes);

    public static native byte @Nullable [] classBytes(Class<?> type);

    public static native void trackClassLoader(ClassLoader loader);

    public static native void hookCurrentThread();

    public static native void unregisterNatives(ClassLoader loader);

    public static native int releaseGlobalRefs(ClassLoader loader);

    public static native boolean pinNativeLibrary(String path);

    public static native boolean isNativeLibraryLoaded(String path);

    public static native void forceGc();

    public static native String[] retainers(ClassLoader loader, int limit);
}

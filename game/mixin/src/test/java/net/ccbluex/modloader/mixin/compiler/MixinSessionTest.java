package net.ccbluex.modloader.mixin.compiler;

import mod.Resettable;
import net.ccbluex.modloader.Framework;
import org.junit.jupiter.api.BeforeAll;
import org.junit.jupiter.api.Test;
import org.spongepowered.asm.mixin.FabricUtil;

import java.io.File;
import java.io.InputStream;
import java.lang.reflect.AccessibleObject;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.net.URL;
import java.net.URLClassLoader;
import java.util.ArrayList;
import java.util.List;
import java.util.Set;
import java.util.function.Function;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotSame;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertSame;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

/**
 * @agent claude-fable-5-2
 * @agent claude-opus-5-5
 * @agent deepseek-v4.1-flash-free
 * @agent qwen-4-max
 */
class MixinSessionTest {
    /**
     * A MixinSession in a class loader of its own, as in the game; a second one in this loader would meet Mixin's statics.
     *
     * @agent claude-fable-5-2
     * @agent claude-opus-5-5
     */
    private static final class Session {
        private final Object session;

        /** @param replacements owner, in, replaced and by of each {@link Framework.Replacement}, one after the other */
        Session(String... replacements) throws Exception {
            this(name -> null, replacements);
        }

        /** @param classes bytes of a class as the game loaded it */
        Session(Function<String, byte[]> classes, String... replacements) throws Exception {
            List<URL> classPath = new ArrayList<>();
            for (String entry : System.getProperty("java.class.path").split(File.pathSeparator)) {
                classPath.add(new File(entry).toURI().toURL());
            }
            ClassLoader loader = new URLClassLoader(classPath.toArray(URL[]::new), ClassLoader.getPlatformClassLoader());
            Constructor<?> replacement = loader.loadClass(Framework.Replacement.class.getName()).getDeclaredConstructors()[0];
            List<Object> replaced = new ArrayList<>();
            for (int i = 0; i < replacements.length; i += 4) {
                replaced.add(replacement.newInstance(replacements[i], replacements[i + 1], replacements[i + 2], replacements[i + 3]));
            }
            Constructor<?> constructor = loader.loadClass(MixinSession.class.getName())
                    .getDeclaredConstructor(Function.class, Function.class, boolean.class, List.class);
            constructor.setAccessible(true);
            session = constructor.newInstance((Function<String, byte[]>) name -> null, classes, false, replaced);
        }

        @SuppressWarnings("unchecked")
        <T> T call(String name, Object... arguments) throws Throwable {
            for (Method method : session.getClass().getDeclaredMethods()) {
                if (method.getName().equals(name)) {
                    method.setAccessible(true);
                    try {
                        return (T) method.invoke(session, arguments);
                    } catch (InvocationTargetException e) {
                        throw e.getCause();
                    }
                }
            }
            throw new NoSuchMethodException(name);
        }
    }

    /**
     * Defines the mixed Counter and the classes Mixin generates for it.
     *
     * @agent claude-fable-5-2
     */
    private static final class MixedClassLoader extends ClassLoader {
        private final Session session;
        private final String target;
        private final byte[] bytes;

        MixedClassLoader(Session session, byte[] bytes) {
            this(session, "game.Counter", bytes);
        }

        MixedClassLoader(Session session, String target, byte[] bytes) {
            super(MixinSessionTest.class.getClassLoader());
            this.session = session;
            this.target = target;
            this.bytes = bytes;
        }

        @Override
        protected Class<?> loadClass(String name, boolean link) throws ClassNotFoundException {
            synchronized (getClassLoadingLock(name)) {
                Class<?> loaded = findLoadedClass(name);
                if (loaded != null) {
                    return loaded;
                }
                try {
                    byte[] defined = name.equals(target) ? bytes : session.call("generate", name);
                    return defined != null ? defineClass(name, defined, 0, defined.length) : super.loadClass(name, link);
                } catch (Throwable t) {
                    throw new ClassNotFoundException(name, t);
                }
            }
        }
    }

    private static Session session;
    private static byte[] original;
    private static byte[] mixed;

    @BeforeAll
    static void mix() throws Throwable {
        try (InputStream in = MixinSessionTest.class.getResourceAsStream("/game/Counter.class")) {
            original = in.readAllBytes();
        }
        session = new Session();
        session.call("add", "fixture", "fixture.mixins.json", false, FabricUtil.COMPATIBILITY_LATEST);
        assertEquals(Set.of("game.Counter"), session.call("targets"));
        mixed = session.call("transform", "game.Counter", original);
    }

    private static Object call(Object counter, String method) throws Exception {
        Method found = counter.getClass().getMethod(method);
        return found.invoke(counter);
    }

    @Test
    void appliesEveryKindOfMixin() throws Exception {
        assertNotSame(original, mixed);
        Object counter = new MixedClassLoader(session, mixed).loadClass("game.Counter").getConstructor().newInstance();

        assertEquals(6, call(counter, "limit"), "@Inject with @Shadow field, @Shadow method and @Unique field");
        call(counter, "tick");
        call(counter, "tick");
        assertEquals(2, call(counter, "getCount"), "@Accessor");
        assertEquals(1, call(counter, "invokeStep"), "@Invoker");
        assertEquals(40, call(counter, "doubled"), "@Redirect");
        assertEquals("mixed=2", call(counter, "describe"), "@ModifyArgs");
        assertEquals(1006, call(counter, "tripled"), "@WrapOperation");
        ((Resettable) counter).reset();
        assertEquals(0, call(counter, "getCount"), "duck interface");
    }

    @Test
    void appliesAChangeBeforeASuperCall() throws Throwable {
        byte[] originalConstructed;
        try (InputStream in = MixinSessionTest.class.getResourceAsStream("/game/Constructed.class")) {
            originalConstructed = in.readAllBytes();
        }
        Session constructor = new Session();
        constructor.call("add", "constructor", "constructor.mixins.json", false, FabricUtil.COMPATIBILITY_LATEST);
        byte[] constructed = constructor.call("transform", "game.Constructed", originalConstructed);
        Class<?> type = new MixedClassLoader(constructor, "game.Constructed", constructed)
                .loadClass("game.Constructed");
        Object instance = type.getConstructor(int.class).newInstance(5);
        assertEquals(15, type.getMethod("value").invoke(instance));
        assertEquals(10, type.getMethod("base").invoke(instance));
    }

    @Test
    void passesALocalStoredBeforeASuperCall() throws Throwable {
        byte[] originalStored;
        try (InputStream in = MixinSessionTest.class.getResourceAsStream("/game/Stored.class")) {
            originalStored = in.readAllBytes();
        }
        Session stored = new Session();
        stored.call("add", "stored", "stored.mixins.json", false, FabricUtil.COMPATIBILITY_LATEST);
        byte[] mixed = stored.call("transform", "game.Stored", originalStored);
        Class<?> type = new MixedClassLoader(stored, "game.Stored", mixed).loadClass("game.Stored");
        Object instance = type.getConstructor(int.class).newInstance(5);
        assertEquals(60, type.getMethod("value").invoke(instance));
        assertEquals(6, type.getMethod("base").invoke(instance));
    }

    @Test
    void leavesOtherClassesAlone() throws Throwable {
        assertSame(original, session.call("transform", "game.Other", original));
        assertNull(session.call("generate", "game.Unknown"));
    }

    @Test
    void throwsWhenAMixinDoesNotApply() throws Throwable {
        Session broken = new Session();
        broken.call("add", "broken", "broken.mixins.json", false, FabricUtil.COMPATIBILITY_LATEST);
        Throwable failure = assertThrows(IllegalStateException.class, () -> broken.call("transform", "game.Counter", original));
        assertTrue(failure.getMessage().contains("MissingFieldMixin") && failure.getMessage().contains("@Shadow field missing"), failure.toString());
    }

    @Test
    void dropsARelaxedHandlerThatDoesNotFit() throws Throwable {
        Session relaxed = new Session();
        relaxed.call("add", "misfit", "misfit.mixins.json", true, FabricUtil.COMPATIBILITY_LATEST);
        byte[] mixed = relaxed.call("transform", "game.Counter", original);
        Object counter = new MixedClassLoader(relaxed, mixed).loadClass("game.Counter").getConstructor().newInstance();
        assertEquals(7, call(counter, "limit"), "the handler that fits");
        assertEquals(1, call(counter, "tick"));
        call(counter, "tick");
        assertEquals(4, call(counter, "doubled"), "the game's own method in place of an accessor of the same name");
        Field dropped = relaxed.session.getClass().getClassLoader().loadClass(MixinHost.class.getName()).getDeclaredField("dropped");
        dropped.setAccessible(true);
        assertEquals("{game.Counter=[mod.misfit.MisfitCounterMixin.tick, which does not fit game.Counter]}", dropped.get(null).toString());
    }

    @Test
    void pointsRelaxedInjectorsAtReplacements() throws Throwable {
        Session relaxed = new Session("game/Counter", null, "limitOf", "limit",
                "game/Counter", "doubled", "Lgame/Counter;doubleOf(I)I", "Lgame/Counter;twice(I)I");
        relaxed.call("add", "moved", "moved.mixins.json", true, FabricUtil.COMPATIBILITY_LATEST);
        byte[] mixed = relaxed.call("transform", "game.Counter", original);
        Object counter = new MixedClassLoader(relaxed, mixed).loadClass("game.Counter").getConstructor().newInstance();
        assertEquals(9, call(counter, "limit"), "a replaced method");
        call(counter, "tick");
        assertEquals(10, call(counter, "doubled"), "a replaced call");
    }

    @Test
    void pointsRelaxedInjectorsAtAReplacementOfAMethodTheClassKeeps() throws Throwable {
        Session relaxed = new Session("game/Counter", null, "limit", "doubled");
        relaxed.call("add", "misfit", "misfit.mixins.json", true, FabricUtil.COMPATIBILITY_LATEST);
        byte[] mixed = relaxed.call("transform", "game.Counter", original);
        Object counter = new MixedClassLoader(relaxed, mixed).loadClass("game.Counter").getConstructor().newInstance();
        assertEquals(100, call(counter, "limit"));
        assertEquals(7, call(counter, "doubled"));
    }

    @Test
    void pinsARelaxedInjectorToTheOverloadItFits() throws Throwable {
        Session relaxed = new Session();
        relaxed.call("add", "overload", "overload.mixins.json", true, FabricUtil.COMPATIBILITY_LATEST);
        byte[] mixed = relaxed.call("transform", "game.Counter", original);
        Class<?> type = new MixedClassLoader(relaxed, mixed).loadClass("game.Counter");
        Object counter = type.getConstructor().newInstance();
        assertEquals(1005, type.getMethod("offset", int.class).invoke(counter, 5));
        assertEquals(2, type.getMethod("offset", String.class).invoke(counter, "ab"));
        assertEquals(-10, type.getMethod("scale", int.class).invoke(counter, -5));
        assertEquals(3, type.getMethod("scale", String.class).invoke(counter, "abc"));
    }

    @Test
    void injectsAtCallsTheGamesMixinsReplaced() throws Throwable {
        Session game = new Session();
        game.call("add", "game", "game.mixins.json", false, FabricUtil.COMPATIBILITY_LATEST);
        byte[] started = game.call("transform", "game.Counter", original);
        Session relaxed = new Session(name -> name.equals("game.Counter") ? started : null);
        relaxed.call("add", "chained", "chained.mixins.json", true, FabricUtil.COMPATIBILITY_LATEST);
        byte[] mixed = relaxed.call("transform", "game.Counter", started);
        Object counter = new MixedClassLoader(relaxed, mixed).loadClass("game.Counter").getConstructor().newInstance();
        call(counter, "tick");
        assertEquals(1008, call(counter, "tripled"), "a value of a call the game wrapped, after its wrap");
        assertEquals(1200, call(counter, "doubled"), "a wrap around the game's redirect");
        assertEquals("fast=0!", call(counter, "describe"), "a call in the game's cancelling handler");
    }

    @Test
    void mergesOverAMethodAnotherSessionMerged() throws Throwable {
        Session game = new Session();
        game.call("add", "first", "first.mixins.json", false, FabricUtil.COMPATIBILITY_LATEST);
        byte[] started = game.call("transform", "game.Counter", original);
        Session later = new Session();
        later.call("add", "second", "second.mixins.json", false, FabricUtil.COMPATIBILITY_LATEST);
        byte[] mixed = later.call("transform", "game.Counter", started);
        Object counter = new MixedClassLoader(later, mixed).loadClass("game.Counter").getConstructor().newInstance();
        assertEquals(2, call(counter, "limit"));
    }

    @Test
    void throwsForAMissingConfig() throws Exception {
        Session empty = new Session();
        Throwable failure = assertThrows(IllegalStateException.class, () -> empty.call("add", "nobody", "nowhere.mixins.json", false, FabricUtil.COMPATIBILITY_LATEST));
        assertTrue(failure.getMessage().contains("nowhere.mixins.json"), failure.toString());
    }

    @Test
    void missesATargetAsTheCompatibilityLevelAllows() throws Throwable {
        Session older = new Session();
        older.call("add", "absent", "absent.mixins.json", false, FabricUtil.COMPATIBILITY_0_10_0);
        assertEquals(Set.of(), older.call("targets"));

        Session latest = new Session();
        latest.call("add", "absent", "absent.mixins.json", false, FabricUtil.COMPATIBILITY_LATEST);
        Throwable failure = assertThrows(IllegalStateException.class, () -> latest.call("targets"));
        assertTrue(failure.toString().contains("game.Missing"), failure.toString());
    }
}

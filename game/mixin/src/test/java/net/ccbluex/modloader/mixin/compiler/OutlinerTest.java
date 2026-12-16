package net.ccbluex.modloader.mixin.compiler;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.File;
import java.io.InputStream;
import java.lang.invoke.CallSite;
import java.lang.invoke.ConstantCallSite;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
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
import java.util.stream.Stream;
import net.ccbluex.modloader.Framework;
import net.ccbluex.modloader.bridge.Bridge;
import org.junit.jupiter.api.Test;
import org.objectweb.asm.ClassReader;
import org.objectweb.asm.ClassWriter;
import org.objectweb.asm.Label;
import org.objectweb.asm.MethodVisitor;
import org.objectweb.asm.Opcodes;
import org.objectweb.asm.tree.ClassNode;
import org.objectweb.asm.tree.MethodNode;
import org.spongepowered.asm.mixin.FabricUtil;

/**
 * Exercises {@link Outliner} together with {@link Rewriter} and {@link Bridge} under real JVM verification,
 * loading the redefined target class separately from its companion so direct references to moved methods fail.
 *
 * @agent gemini-4-neon
 */
class OutlinerTest {

    private static byte[] readResource(String path) throws Exception {
        try (InputStream in = OutlinerTest.class.getResourceAsStream(path)) {
            return in.readAllBytes();
        }
    }

    private static ClassNode readExpanded(byte[] bytes) {
        ClassNode node = new ClassNode();
        new ClassReader(bytes).accept(node, ClassReader.EXPAND_FRAMES);
        return node;
    }

    private static byte[] writeAsIs(ClassNode node) {
        ClassWriter writer = new ClassWriter(0);
        node.accept(writer);
        return writer.toByteArray();
    }

    private static byte[] mix(String mod, String config, String target, byte[] original) throws Throwable {
        List<URL> classPath = new ArrayList<>();
        for (String entry : System.getProperty("java.class.path").split(File.pathSeparator)) {
            classPath.add(new File(entry).toURI().toURL());
        }
        try (URLClassLoader loader = new URLClassLoader(classPath.toArray(URL[]::new),
                ClassLoader.getPlatformClassLoader())) {
            Constructor<?> ctor = loader.loadClass(MixinSession.class.getName())
                    .getDeclaredConstructor(Function.class, Function.class, boolean.class, List.class);
            ctor.setAccessible(true);
            Object session = ctor.newInstance(
                    (Function<String, byte[]>) name -> null,
                    (Function<String, byte[]>) name -> null,
                    false,
                    List.<Framework.Replacement>of());
            invoke(session, "add", mod, config, false, FabricUtil.COMPATIBILITY_LATEST);
            return invoke(session, "transform", target, original);
        }
    }

    @SuppressWarnings("unchecked")
    private static <T> T invoke(Object target, String name, Object... arguments) throws Throwable {
        for (Method method : target.getClass().getDeclaredMethods()) {
            if (method.getName().equals(name)) {
                method.setAccessible(true);
                try {
                    return (T) method.invoke(target, arguments);
                } catch (InvocationTargetException e) {
                    throw e.getCause();
                }
            }
        }
        throw new NoSuchMethodException(name);
    }

    private static Class<?> outlineAndLoad(byte[] original, byte[] mixed, String targetName,
            String companionInternalName, RunnableWithClass verify) throws Throwable {
        ClassFiles files = new ClassFiles(OutlinerTest.class.getClassLoader());
        Outliner.Outline outline = Outliner.outline(files, files, readExpanded(original), readExpanded(mixed),
                companionInternalName, false, true);
        Rewriter rewriter = new Rewriter(files, Set.of());
        rewriter.rewrite(outline.companion(), files, new Rewriter.Companion(
                outline.target().name, outline.companion().name, outline.methods(), Set.of()));

        byte[] targetBytes = writeAsIs(outline.target());
        byte[] companionBytes = writeAsIs(outline.companion());
        String companionBinary = companionInternalName.replace('/', '.');

        // Separate loaders: targetLoader cannot see companionBinary, matching a redefined game class.
        ClassLoader targetLoader = new ClassLoader(OutlinerTest.class.getClassLoader()) {
            @Override
            protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
                synchronized (getClassLoadingLock(name)) {
                    Class<?> loaded = findLoadedClass(name);
                    if (loaded != null) {
                        return loaded;
                    }
                    if (name.equals(targetName)) {
                        return defineClass(name, targetBytes, 0, targetBytes.length);
                    }
                    return super.loadClass(name, resolve);
                }
            }
        };
        ClassLoader companionLoader = new ClassLoader(targetLoader) {
            @Override
            protected Class<?> findClass(String name) throws ClassNotFoundException {
                if (name.equals(companionBinary)) {
                    return defineClass(name, companionBytes, 0, companionBytes.length);
                }
                throw new ClassNotFoundException(name);
            }
        };

        Class<?> targetClass = targetLoader.loadClass(targetName);
        Class<?> companionClass = companionLoader.loadClass(companionBinary);
        MethodHandle previous = Bridge.linker;
        Bridge.linker = MethodHandles.lookup().findStatic(OutlinerTest.class, "testLink",
                MethodType.methodType(CallSite.class, Class.class, Class.class,
                        MethodHandles.Lookup.class, String.class, MethodType.class, Object[].class))
                .bindTo(targetClass).bindTo(companionClass);
        try {
            verify.run(targetClass);
            return targetClass;
        } finally {
            Bridge.linker = previous;
        }
    }

    /** @agent gemini-4-neon */
    @FunctionalInterface
    private interface RunnableWithClass {
        void run(Class<?> type) throws Throwable;
    }

    private static CallSite testLink(Class<?> targetClass, Class<?> companionClass,
            MethodHandles.Lookup caller, String name, MethodType type, Object... arguments)
            throws ReflectiveOperationException {
        String kind = (String) arguments[0];
        String subject = (String) arguments[1];
        MethodHandles.Lookup lookup = MethodHandles.lookup();
        MethodHandle handle;
        if (kind.equals("companion")) {
            assertEquals(companionClass.getName(), subject);
            Method method = Stream.of(companionClass.getMethods())
                    .filter(each -> each.getName().equals(name))
                    .findFirst().orElseThrow(() -> new NoSuchMethodException(subject + "." + name));
            handle = lookup.unreflect(method);
        } else {
            Class<?> owner = subject.equals(targetClass.getName())
                    ? targetClass : Class.forName(subject, false, targetClass.getClassLoader());
            handle = switch (kind) {
                case "getfield", "putfield", "getstatic", "putstatic" -> {
                    Field field = owner.getDeclaredField(name);
                    field.setAccessible(true);
                    yield kind.startsWith("get") ? lookup.unreflectGetter(field) : lookup.unreflectSetter(field);
                }
                case "invokestatic", "invokevirtual", "invokespecial" -> {
                    boolean isStatic = kind.equals("invokestatic");
                    MethodType sig = isStatic ? type : type.dropParameterTypes(0, 1);
                    Method method = owner.getDeclaredMethod(name, sig.parameterArray());
                    method.setAccessible(true);
                    yield lookup.unreflect(method);
                }
                default -> throw new IllegalArgumentException(kind);
            };
        }
        return new ConstantCallSite(handle.asType(type));
    }

    @Test
    void outlinesConstructorChangedBeforeSuperCall() throws Throwable {
        byte[] original = readResource("/game/Constructed.class");
        byte[] mixed = mix("constructor", "constructor.mixins.json", "game.Constructed", original);
        outlineAndLoad(original, mixed, "game.Constructed", "net/ccbluex/modloader/generated/Constructed$1", type -> {
            // Baseline must keep only its original methods; the mixin redirect lives only in the companion.
            assertTrue(Stream.of(type.getDeclaredMethods()).noneMatch(m -> m.getName().contains("doubleCompute")));
            Object instance = type.getConstructor(int.class).newInstance(5);
            assertEquals(10, type.getMethod("base").invoke(instance));
            assertEquals(15, type.getMethod("value").invoke(instance));
        });
    }

    @Test
    void outlinesConstructorStoringParameterBeforeSuperCall() throws Throwable {
        byte[] original = readResource("/game/Stored.class");
        byte[] mixed = mix("stored", "stored.mixins.json", "game.Stored", original);
        outlineAndLoad(original, mixed, "game.Stored", "net/ccbluex/modloader/generated/Stored$1", type -> {
            Object instance = type.getConstructor(int.class).newInstance(5);
            assertEquals(6, type.getMethod("base").invoke(instance));
            assertEquals(60, type.getMethod("value").invoke(instance));
        });
    }

    @Test
    void outlinesConstructorWithNonParameterLongNullAndOverwrittenLocalsAcrossSuper() throws Throwable {
        String internalName = "game/RichPreSuper";
        String binaryName = "game.RichPreSuper";
        byte[] baseline = buildRichPreSuperClass(internalName, 1);
        byte[] mixed = buildRichPreSuperClass(internalName, 10);

        outlineAndLoad(baseline, mixed, binaryName, "net/ccbluex/modloader/generated/RichPreSuper$1", type -> {
            Object instance = type.getConstructor(Object.class, String[].class, int.class)
                    .newInstance("ignored", new String[] {"hello"}, 7);
            assertEquals(7, type.getMethod("base").invoke(instance));
            assertEquals(17, type.getField("intLocal").get(instance));
            assertEquals(100_000_000_007L, type.getField("longLocal").get(instance));
            assertEquals("hello", type.getField("elemLocal").get(instance));
            assertNull(type.getField("nullLocal").get(instance));
        });
    }

    /**
     * Synthesizes a class whose constructor, before {@code super(int)}, overwrites parameter slot 1 (an {@code Object})
     * with an {@code int}, stores a {@code long} (two-slot local), loads a {@code String} via {@code AALOAD}, and
     * stores {@code null} into a {@code String}-typed local, then reads all of them after {@code super(int)}.
     */
    private static byte[] buildRichPreSuperClass(String internalName, int postSuperBonus) {
        ClassWriter cw = new ClassWriter(ClassWriter.COMPUTE_FRAMES);
        cw.visit(Opcodes.V21, Opcodes.ACC_PUBLIC, internalName, null, "game/Base", null);
        cw.visitField(Opcodes.ACC_PUBLIC, "intLocal", "I", null, null).visitEnd();
        cw.visitField(Opcodes.ACC_PUBLIC, "longLocal", "J", null, null).visitEnd();
        cw.visitField(Opcodes.ACC_PUBLIC, "elemLocal", "Ljava/lang/String;", null, null).visitEnd();
        cw.visitField(Opcodes.ACC_PUBLIC, "nullLocal", "Ljava/lang/String;", null, null).visitEnd();

        // <init>(Object reusedSlot1, String[] arr, int input)
        // slots: 0=this, 1=reusedSlot1 (overwritten with int), 2=arr, 3=input, 4-5=long, 6=elem, 7=nullStr
        MethodVisitor mv = cw.visitMethod(Opcodes.ACC_PUBLIC, "<init>",
                "(Ljava/lang/Object;[Ljava/lang/String;I)V", null, null);
        mv.visitCode();
        // Overwrite Object parameter slot 1 with an int before super().
        mv.visitVarInsn(Opcodes.ILOAD, 3);
        mv.visitVarInsn(Opcodes.ISTORE, 1);
        // Store a 2-slot long before super().
        mv.visitLdcInsn(100_000_000_000L);
        mv.visitVarInsn(Opcodes.ILOAD, 3);
        mv.visitInsn(Opcodes.I2L);
        mv.visitInsn(Opcodes.LADD);
        mv.visitVarInsn(Opcodes.LSTORE, 4);
        // Load a String from String[] via AALOAD before super().
        mv.visitVarInsn(Opcodes.ALOAD, 2);
        mv.visitInsn(Opcodes.ICONST_0);
        mv.visitInsn(Opcodes.AALOAD);
        mv.visitVarInsn(Opcodes.ASTORE, 6);
        // Store null before super() and assign it to a String field after super().
        mv.visitInsn(Opcodes.ACONST_NULL);
        mv.visitVarInsn(Opcodes.ASTORE, 7);
        // Call super(input).
        mv.visitVarInsn(Opcodes.ALOAD, 0);
        mv.visitVarInsn(Opcodes.ILOAD, 3);
        mv.visitMethodInsn(Opcodes.INVOKESPECIAL, "game/Base", "<init>", "(I)V", false);
        // After super(): read slot 1 as int, slots 4-5 as long, slot 6 as String, slot 7 as String.
        mv.visitVarInsn(Opcodes.ALOAD, 0);
        mv.visitVarInsn(Opcodes.ILOAD, 1);
        mv.visitIntInsn(Opcodes.BIPUSH, postSuperBonus);
        mv.visitInsn(Opcodes.IADD);
        mv.visitFieldInsn(Opcodes.PUTFIELD, internalName, "intLocal", "I");

        mv.visitVarInsn(Opcodes.ALOAD, 0);
        mv.visitVarInsn(Opcodes.LLOAD, 4);
        mv.visitFieldInsn(Opcodes.PUTFIELD, internalName, "longLocal", "J");

        mv.visitVarInsn(Opcodes.ALOAD, 0);
        mv.visitVarInsn(Opcodes.ALOAD, 6);
        mv.visitFieldInsn(Opcodes.PUTFIELD, internalName, "elemLocal", "Ljava/lang/String;");

        mv.visitVarInsn(Opcodes.ALOAD, 0);
        mv.visitVarInsn(Opcodes.ALOAD, 7);
        mv.visitFieldInsn(Opcodes.PUTFIELD, internalName, "nullLocal", "Ljava/lang/String;");

        mv.visitInsn(Opcodes.RETURN);
        mv.visitMaxs(0, 0);
        mv.visitEnd();
        cw.visitEnd();
        return cw.toByteArray();
    }

    @Test
    void leavesBaselineUntouchedWhenRelaxedPrefixChangeFails() throws Exception {
        byte[] baselineBytes = readResource("/game/Constructed.class");
        ClassNode baseline = readExpanded(baselineBytes);
        ClassNode mixed = buildConstructorJumpingPastSuper();

        ClassFiles files = new ClassFiles(OutlinerTest.class.getClassLoader());
        assertThrows(UnsupportedOperationException.class, () -> Outliner.outline(
                files, files, readExpanded(baselineBytes), buildConstructorJumpingPastSuper(),
                "net/ccbluex/modloader/generated/Constructed$fail", false, true));

        Outliner.Outline relaxed = Outliner.outline(files, files, baseline, mixed,
                "net/ccbluex/modloader/generated/Constructed$relaxed", true, true);
        assertFalse(relaxed.skipped().isEmpty(), "expected relaxed mode to record skipped prefix change");
        MethodNode originalInit = readExpanded(baselineBytes).methods.stream()
                .filter(m -> m.name.equals("<init>")).findFirst().orElseThrow();
        MethodNode resultingInit = relaxed.target().methods.stream()
                .filter(m -> m.name.equals("<init>")).findFirst().orElseThrow();
        assertEquals(originalInit.instructions.size(), resultingInit.instructions.size(),
                "baseline constructor must not be partially mutated when prefix replacement fails");
    }

    private static ClassNode buildConstructorJumpingPastSuper() throws Exception {
        ClassNode node = readExpanded(readResource("/game/Constructed.class"));
        MethodNode init = node.methods.stream().filter(m -> m.name.equals("<init>")).findFirst().orElseThrow();
        ClassWriter cw = new ClassWriter(ClassWriter.COMPUTE_FRAMES);
        cw.visit(Opcodes.V21, Opcodes.ACC_PUBLIC, "game/Constructed", null, "game/Base", null);
        MethodVisitor mv = cw.visitMethod(Opcodes.ACC_PUBLIC, "<init>", "(I)V", null, null);
        mv.visitCode();
        Label after = new Label();
        mv.visitVarInsn(Opcodes.ILOAD, 1);
        mv.visitJumpInsn(Opcodes.IFLT, after);
        mv.visitVarInsn(Opcodes.ALOAD, 0);
        mv.visitVarInsn(Opcodes.ILOAD, 1);
        mv.visitMethodInsn(Opcodes.INVOKESPECIAL, "game/Base", "<init>", "(I)V", false);
        mv.visitInsn(Opcodes.RETURN);
        mv.visitLabel(after);
        mv.visitTypeInsn(Opcodes.NEW, "java/lang/IllegalArgumentException");
        mv.visitInsn(Opcodes.DUP);
        mv.visitMethodInsn(Opcodes.INVOKESPECIAL, "java/lang/IllegalArgumentException", "<init>", "()V", false);
        mv.visitInsn(Opcodes.ATHROW);
        mv.visitMaxs(0, 0);
        mv.visitEnd();
        cw.visitEnd();
        ClassNode synthesized = readExpanded(cw.toByteArray());
        init.instructions = synthesized.methods.getFirst().instructions;
        init.tryCatchBlocks = synthesized.methods.getFirst().tryCatchBlocks;
        return node;
    }
}

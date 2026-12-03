package net.ccbluex.modloader.fabric;

import java.io.File;
import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassHierarchyResolver;
import java.lang.classfile.ClassTransform;
import java.lang.classfile.Opcode;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDescs;
import java.lang.constant.MethodTypeDesc;
import java.lang.reflect.Array;
import java.lang.reflect.Field;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

/**
 * @agent claude-opus-5-5
 */
public final class KeyMappings {

    private static final String HELPER = "net/fabricmc/fabric/api/client/keymapping/v1/KeyMappingHelper";
    private static final StackWalker CALLER = StackWalker.getInstance(StackWalker.Option.RETAIN_CLASS_REFERENCE);
    private static final Map<ClassLoader, List<Object>> registered = new ConcurrentHashMap<>();

    private KeyMappings() {
    }

    static byte[] adapt(ClassLoader loader, byte[] modClass) {
        if (!new String(modClass, StandardCharsets.ISO_8859_1).contains(HELPER)) {
            return modClass;
        }
        ClassDesc keyMapping = ClassDesc.of("net.minecraft.client.KeyMapping");
        ClassDesc self = ClassDesc.of(KeyMappings.class.getName());
        MethodTypeDesc register = MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object);
        ClassFile files = ClassFile.of(ClassFile.ClassHierarchyResolverOption.of(
                ClassHierarchyResolver.defaultResolver().orElse(ClassHierarchyResolver.ofResourceParsing(loader))));
        return files.transformClass(files.parse(modClass), ClassTransform.transformingMethodBodies((code, element) -> {
            if (element instanceof InvokeInstruction call && call.opcode() == Opcode.INVOKESTATIC
                    && call.owner().asInternalName().equals(HELPER) && call.name().equalsString("registerKeyMapping")) {
                code.invokestatic(self, "register", register);
                code.checkcast(keyMapping);
            } else {
                code.with(element);
            }
        }));
    }

    public static Object register(Object key) throws ReflectiveOperationException, IOException {
        Object options = options();
        Field all = options.getClass().getField("keyMappings");
        Object[] current = (Object[]) all.get(options);
        Class<?> type = current.getClass().getComponentType();
        Object[] grown = Arrays.copyOf(current, current.length + 1);
        grown[current.length] = key;
        all.setAccessible(true);
        all.set(options, grown);

        String name = (String) type.getMethod("getName").invoke(key);
        File file = (File) options.getClass().getMethod("getFile").invoke(options);
        if (file.isFile()) {
            String prefix = "key_" + name + ":";
            for (String line : Files.readAllLines(file.toPath())) {
                if (line.startsWith(prefix)) {
                    Class<?> input = type.getClassLoader().loadClass("com.mojang.blaze3d.platform.InputConstants");
                    Object saved = input.getMethod("getKey", String.class).invoke(null, line.substring(prefix.length()));
                    type.getMethod("setKey", saved.getClass()).invoke(key, saved);
                }
            }
        }
        type.getMethod("resetMapping").invoke(null);
        registered.computeIfAbsent(CALLER.getCallerClass().getClassLoader(), _ -> new ArrayList<>()).add(key);
        return key;
    }

    static void remove(ClassLoader loader) {
        List<Object> keys = registered.remove(loader);
        if (keys == null) {
            return;
        }
        try {
            Object options = options();
            Field all = options.getClass().getField("keyMappings");
            Object[] current = (Object[]) all.get(options);
            Object[] kept = Arrays.stream(current).filter(key -> !keys.contains(key))
                    .toArray(size -> (Object[]) Array.newInstance(
                            current.getClass().getComponentType(), size));
            all.setAccessible(true);
            all.set(options, kept);
            Class<?> type = current.getClass().getComponentType();
            Field byName = type.getDeclaredField("ALL");
            byName.setAccessible(true);
            ((Map<?, ?>) byName.get(null)).values().removeIf(keys::contains);
            type.getMethod("resetMapping").invoke(null);
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }

    private static Object options() throws ReflectiveOperationException {
        Class<?> minecraft = Class.forName("net.minecraft.client.Minecraft", false, KeyMappings.class.getClassLoader());
        Object game = minecraft.getMethod("getInstance").invoke(null);
        return minecraft.getField("options").get(game);
    }
}

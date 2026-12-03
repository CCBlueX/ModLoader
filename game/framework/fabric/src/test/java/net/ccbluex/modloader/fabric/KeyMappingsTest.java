package net.ccbluex.modloader.fabric;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.lang.classfile.ClassFile;
import java.lang.classfile.CodeModel;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.TypeCheckInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.util.List;
import org.junit.jupiter.api.Test;

/** @agent claude-opus-5-5 */
class KeyMappingsTest {

    private static final ClassDesc KEY_MAPPING = ClassDesc.of("net.minecraft.client.KeyMapping");

    @Test
    void registersThroughTheLoaderOnceTheGameRuns() throws ReflectiveOperationException {
        byte[] mod = ClassFile.of().build(ClassDesc.of("mod.Keys"), type -> type.withMethodBody("bind",
                MethodTypeDesc.of(KEY_MAPPING, KEY_MAPPING), ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC,
                code -> code.aload(0)
                        .invokestatic(ClassDesc.of("net.fabricmc.fabric.api.client.keymapping.v1.KeyMappingHelper"),
                                "registerKeyMapping", MethodTypeDesc.of(KEY_MAPPING, KEY_MAPPING))
                        .areturn()));

        byte[] adapted = KeyMappings.adapt(getClass().getClassLoader(), mod);

        CodeModel code = ClassFile.of().parse(adapted).methods().getFirst().code().orElseThrow();
        List<String> calls = code.elementStream().<String>mapMulti((element, out) -> {
            if (element instanceof InvokeInstruction call) {
                out.accept(call.owner().asInternalName() + "." + call.name().stringValue());
            } else if (element instanceof TypeCheckInstruction check) {
                out.accept("checkcast " + check.type().asInternalName());
            }
        }).toList();
        assertEquals(List.of("net/ccbluex/modloader/fabric/KeyMappings.register",
                "checkcast net/minecraft/client/KeyMapping"), calls);
        Class.forName("mod.Keys", true, new ClassLoader(getClass().getClassLoader()) {
            @Override
            protected Class<?> findClass(String name) throws ClassNotFoundException {
                if (!name.equals("mod.Keys")) {
                    throw new ClassNotFoundException(name);
                }
                return defineClass(name, adapted, 0, adapted.length);
            }
        });
    }
}

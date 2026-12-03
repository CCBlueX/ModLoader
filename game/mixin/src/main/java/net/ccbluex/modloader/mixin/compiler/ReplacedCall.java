package net.ccbluex.modloader.mixin.compiler;

import org.jspecify.annotations.Nullable;
import org.objectweb.asm.Handle;
import org.objectweb.asm.Opcodes;
import org.objectweb.asm.Type;
import org.objectweb.asm.tree.AbstractInsnNode;
import org.objectweb.asm.tree.ClassNode;
import org.objectweb.asm.tree.FieldInsnNode;
import org.objectweb.asm.tree.InvokeDynamicInsnNode;
import org.objectweb.asm.tree.MethodInsnNode;
import org.objectweb.asm.tree.MethodNode;
import org.objectweb.asm.tree.InsnList;
import org.spongepowered.asm.mixin.MixinEnvironment;
import org.spongepowered.asm.mixin.injection.InjectionPoint;
import org.spongepowered.asm.mixin.injection.struct.InjectionPointData;
import org.spongepowered.asm.mixin.injection.struct.InjectionNodes.InjectionNode;
import org.spongepowered.asm.mixin.injection.struct.Target;
import org.spongepowered.asm.mixin.transformer.ext.IExtension;
import org.spongepowered.asm.mixin.transformer.ext.ITargetClassContext;

import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.Collection;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Set;

/**
 * A call in a method of a class as loaded that a game's mixin replaced by a call of its handler: a
 * {@code @WrapOperation}, whose bridge still makes the call, or a {@code @Redirect}, found by what the class file
 * calls and the loaded class no longer does. Injectors of a relaxed mixin at the call get the handler call instead,
 * as a second mixin at the same call gets it in one Mixin run.
 *
 * @param method   name and descriptor of the method with the handler call
 * @param handler  the handler call
 * @param ordinal  which call of the handler in the method
 * @param position the handler call's index among the method's instructions
 * @param original the call the handler took the place of
 * @param isWrap   whether a {@code @WrapOperation} made the handler call
 * @agent claude-opus-5-5
 */
record ReplacedCall(String method, MethodInsnNode handler, int ordinal, int position, AbstractInsnNode original,
        boolean isWrap) {

    private static final String MERGED = "Lorg/spongepowered/asm/mixin/transformer/meta/MixinMerged;";
    private static final String OPERATION = "/injector/wrapoperation/Operation;";
    private static final String CALLBACK = "Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfo";

    /** What {@link Nodes} gives Mixin, by internal class name. */
    static final Map<String, List<ReplacedCall>> byClass = new HashMap<>();

    /** The replaced calls of the loaded class, by the calls its class file has. */
    static List<ReplacedCall> in(ClassNode loaded, @Nullable ClassNode original) {
        List<ReplacedCall> found = new ArrayList<>();
        for (MethodNode method : loaded.methods) {
            List<ReplacedCall> replaced = new ArrayList<>();
            Map<String, Integer> calls = new HashMap<>();
            int position = 0;
            for (AbstractInsnNode instruction : method.instructions) {
                position++;
                if (!(instruction instanceof MethodInsnNode call) || !isHandler(loaded, call)
                        || call.desc.contains(CALLBACK)) {
                    continue;
                }
                int ordinal = calls.merge(call.name + call.desc, 1, Integer::sum) - 1;
                boolean isWrap = call.desc.contains(OPERATION);
                AbstractInsnNode replacing = isWrap ? wrapped(loaded, call) : call;
                if (replacing != null) {
                    replaced.add(new ReplacedCall(method.name + method.desc, call, ordinal, position, replacing,
                            isWrap));
                }
            }
            found.addAll(redirected(loaded, method, original, replaced));
        }
        return found;
    }

    /**
     * The replaced calls with the call each redirect handler took the place of, matched to the calls the class file
     * has more of than the loaded method; the others as they are.
     */
    private static List<ReplacedCall> redirected(ClassNode loaded, MethodNode method, @Nullable ClassNode original,
            List<ReplacedCall> replaced) {
        List<ReplacedCall> found = new ArrayList<>();
        List<ReplacedCall> pending = new ArrayList<>();
        for (ReplacedCall call : replaced) {
            (call.original instanceof MethodInsnNode inner && isHandler(loaded, inner) ? pending : found).add(call);
        }
        MethodNode before = original == null ? null : original.methods.stream()
                .filter(each -> each.name.equals(method.name) && each.desc.equals(method.desc)).findFirst().orElse(null);
        if (pending.isEmpty() || before == null) {
            return found;
        }
        Map<String, Integer> remaining = new HashMap<>();
        method.instructions.forEach(instruction -> {
            if (key(instruction) instanceof String key) {
                remaining.merge(key, 1, Integer::sum);
            }
        });
        found.forEach(call -> remaining.merge(Objects.requireNonNull(key(call.original)), 1, Integer::sum));
        List<AbstractInsnNode> missing = new ArrayList<>();
        for (AbstractInsnNode instruction : before.instructions) {
            if (key(instruction) instanceof String key) {
                if (remaining.getOrDefault(key, 0) > 0) {
                    remaining.merge(key, -1, Integer::sum);
                } else {
                    missing.add(instruction);
                }
            }
        }
        for (ReplacedCall call : pending) {
            for (AbstractInsnNode candidate : missing) {
                if (fits((MethodInsnNode) call.original, candidate)) {
                    missing.remove(candidate);
                    found.add(new ReplacedCall(call.method, call.handler, call.ordinal, call.position,
                            candidate.clone(Map.of()), call.isWrap));
                    break;
                }
            }
        }
        return found;
    }

    /** Whether a redirect handler with this descriptor takes the place of the call: its arguments come first. */
    private static boolean fits(MethodInsnNode handler, AbstractInsnNode call) {
        Type[] arguments = Type.getArgumentTypes(handler.desc);
        List<Type> expected = new ArrayList<>();
        Type result;
        if (call instanceof MethodInsnNode method) {
            if (method.getOpcode() != Opcodes.INVOKESTATIC) {
                expected.add(Type.getObjectType(method.owner));
            }
            expected.addAll(List.of(Type.getArgumentTypes(method.desc)));
            result = Type.getReturnType(method.desc);
        } else if (call instanceof FieldInsnNode field) {
            if (field.getOpcode() == Opcodes.GETFIELD || field.getOpcode() == Opcodes.PUTFIELD) {
                expected.add(Type.getObjectType(field.owner));
            }
            boolean isGet = field.getOpcode() == Opcodes.GETFIELD || field.getOpcode() == Opcodes.GETSTATIC;
            if (!isGet) {
                expected.add(Type.getType(field.desc));
            }
            result = isGet ? Type.getType(field.desc) : Type.VOID_TYPE;
        } else {
            return false;
        }
        if (!Type.getReturnType(handler.desc).equals(result) || arguments.length < expected.size()) {
            return false;
        }
        for (int i = 0; i < expected.size(); i++) {
            if (!arguments[i].equals(expected.get(i))) {
                return false;
            }
        }
        return true;
    }

    /**
     * The call the operation the handler call gets stands for: the one in the bridge of the operation made last
     * before the handler call whose bridge does not call another wrap's handler. Each wrap around a call already
     * wrapped makes its operation after the inner one, and the inner one's handler call is in its bridge.
     */
    private static @Nullable AbstractInsnNode wrapped(ClassNode loaded, MethodInsnNode call) {
        for (AbstractInsnNode at = call.getPrevious(); at != null; at = at.getPrevious()) {
            if (at instanceof MethodInsnNode other && other.desc.contains(OPERATION) && isHandler(loaded, other)) {
                return null;
            }
            if (!(at instanceof InvokeDynamicInsnNode operation) || !operation.desc.endsWith(OPERATION)) {
                continue;
            }
            MethodNode bridge = null;
            for (Object argument : operation.bsmArgs) {
                if (argument instanceof Handle handle && handle.getOwner().equals(loaded.name)) {
                    bridge = loaded.methods.stream().filter(each -> each.name.equals(handle.getName())
                            && each.desc.equals(handle.getDesc())).findFirst().orElse(null);
                }
            }
            AbstractInsnNode wrapped = null;
            for (AbstractInsnNode instruction : bridge == null ? new InsnList() : bridge.instructions) {
                if (instruction instanceof FieldInsnNode
                        || instruction instanceof MethodInsnNode inner && !isBoxing(inner)) {
                    wrapped = instruction;
                }
            }
            if (wrapped != null && !(wrapped instanceof MethodInsnNode inner && inner.desc.contains(OPERATION)
                    && isHandler(loaded, inner))) {
                return wrapped.clone(Map.of());
            }
        }
        return null;
    }

    private static boolean isBoxing(MethodInsnNode call) {
        return call.owner.startsWith("java/lang/") && Set.of("Boolean", "Byte", "Character", "Short", "Integer",
                "Long", "Float", "Double", "Number").contains(call.owner.substring("java/lang/".length()))
                && (call.name.equals("valueOf") || call.name.endsWith("Value"));
    }

    static boolean isHandler(ClassNode loaded, MethodInsnNode call) {
        if (!call.owner.equals(loaded.name)) {
            return false;
        }
        for (MethodNode method : loaded.methods) {
            if (method.name.equals(call.name) && method.desc.equals(call.desc)) {
                return method.invisibleAnnotations != null
                        && method.invisibleAnnotations.stream().map(each -> each.desc).anyMatch(MERGED::equals)
                        || method.visibleAnnotations != null && method.visibleAnnotations.stream()
                                .map(each -> each.desc).anyMatch(MERGED::equals);
            }
        }
        return false;
    }

    private static @Nullable String key(AbstractInsnNode instruction) {
        if (instruction instanceof MethodInsnNode call) {
            return "L" + call.owner + ";" + call.name + call.desc;
        }
        if (instruction instanceof FieldInsnNode field) {
            return "L" + field.owner + ";" + field.name + ":" + field.desc + field.getOpcode();
        }
        return null;
    }

    /** The point an injector names for the original call: {@code Lowner;name(desc)} or {@code Lowner;name:desc}. */
    String target() {
        if (original instanceof FieldInsnNode field) {
            return "L" + field.owner + ";" + field.name + ":" + field.desc;
        }
        MethodInsnNode call = (MethodInsnNode) original;
        return "L" + call.owner + ";" + call.name + call.desc;
    }

    /**
     * Hands Mixin, before it applies the mixins of a class, an injection node for each replaced call whose original
     * target is the call and current target the handler call, as the game's mixin left it in one Mixin run.
     *
     * @agent claude-opus-5-5
     */
    static final class Nodes implements IExtension {
        @Override
        public boolean checkActive(MixinEnvironment environment) {
            return true;
        }

        @Override
        public void preApply(ITargetClassContext context) {
            List<ReplacedCall> replaced = byClass.get(context.getClassNode().name);
            if (replaced == null) {
                return;
            }
            try {
                Method targetMethod = context.getClass().getDeclaredMethod("getTargetMethod", MethodNode.class);
                targetMethod.setAccessible(true);
                for (ReplacedCall call : replaced) {
                    MethodNode method = context.getClassNode().methods.stream()
                            .filter(each -> call.method.equals(each.name + each.desc)).findFirst().orElse(null);
                    MethodInsnNode handler = method == null ? null : call.find(method);
                    if (handler == null) {
                        continue;
                    }
                    Target target = (Target) targetMethod.invoke(context, method);
                    if (target.getInjectionNode(handler) != null) {
                        continue;
                    }
                    InjectionNode node = target.addInjectionNode(call.original.clone(Map.of())).replace(handler);
                    if (handler.getOpcode() != Opcodes.INVOKESTATIC) {
                        node.decorate("redirector", Boolean.TRUE);
                    }
                    if (call.isWrap) {
                        node.decorate("mixinextras_wrappedOperation", true);
                    }
                }
            } catch (ReflectiveOperationException e) {
                throw new IllegalStateException("This Mixin version cannot be extended", e);
            }
        }

        @Override
        public void postApply(ITargetClassContext context) {
        }

        @Override
        public void export(MixinEnvironment env, String name, boolean force, ClassNode classNode) {
        }
    }

    /**
     * Finds calls and field accesses by owner, name and descriptor, {@code @At(value = "MODLOADER:CALL", args =
     * {"owner=...", "name=...", "desc=..."})}: the name Mixin gave a merged handler is no member name its own points
     * take, and these may reach into a game mixin's merged handler whatever its priority.
     *
     * @agent claude-opus-5-5
     */
    @InjectionPoint.AtCode(namespace = "MODLOADER", value = "CALL")
    public static final class BeforeCall extends InjectionPoint {
        private final String owner;
        private final String name;
        private final String desc;
        private final int opcode;
        private final int ordinal;

        public BeforeCall(InjectionPointData data) {
            super(data);
            owner = data.get("owner", "");
            name = data.get("name", "");
            desc = data.get("desc", "");
            opcode = data.getOpcode(-1);
            ordinal = data.getOrdinal();
        }

        @Override
        public boolean find(String method, InsnList instructions, Collection<AbstractInsnNode> nodes) {
            int seen = 0;
            boolean isFound = false;
            for (AbstractInsnNode instruction : instructions) {
                boolean isMatch = instruction instanceof MethodInsnNode call && call.owner.equals(owner)
                        && call.name.equals(name) && call.desc.equals(desc)
                        || instruction instanceof FieldInsnNode field && field.owner.equals(owner)
                                && field.name.equals(name) && field.desc.equals(desc)
                                && (opcode < 0 || field.getOpcode() == opcode);
                if (isMatch) {
                    if (ordinal < 0 || seen == ordinal) {
                        nodes.add(instruction);
                        isFound = true;
                    }
                    seen++;
                }
            }
            return isFound;
        }

        @Override
        public boolean checkPriority(int targetPriority, int mixinPriority) {
            return true;
        }
    }

    private @Nullable MethodInsnNode find(MethodNode method) {
        int seen = 0;
        for (AbstractInsnNode instruction : method.instructions) {
            if (instruction instanceof MethodInsnNode call && call.owner.equals(handler.owner)
                    && call.name.equals(handler.name) && call.desc.equals(handler.desc) && seen++ == ordinal) {
                return call;
            }
        }
        return null;
    }
}

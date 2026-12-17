package net.ccbluex.modloader.mixin.compiler;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import org.jspecify.annotations.Nullable;
import org.objectweb.asm.Handle;
import org.objectweb.asm.Opcodes;
import org.objectweb.asm.Type;
import org.objectweb.asm.tree.AbstractInsnNode;
import org.objectweb.asm.tree.ClassNode;
import org.objectweb.asm.tree.FieldInsnNode;
import org.objectweb.asm.tree.FieldNode;
import org.objectweb.asm.tree.FrameNode;
import org.objectweb.asm.tree.IincInsnNode;
import org.objectweb.asm.tree.InsnList;
import org.objectweb.asm.tree.InsnNode;
import org.objectweb.asm.tree.InvokeDynamicInsnNode;
import org.objectweb.asm.tree.JumpInsnNode;
import org.objectweb.asm.tree.LabelNode;
import org.objectweb.asm.tree.LdcInsnNode;
import org.objectweb.asm.tree.LineNumberNode;
import org.objectweb.asm.tree.LookupSwitchInsnNode;
import org.objectweb.asm.tree.MethodInsnNode;
import org.objectweb.asm.tree.MethodNode;
import org.objectweb.asm.tree.TableSwitchInsnNode;
import org.objectweb.asm.tree.TryCatchBlockNode;
import org.objectweb.asm.tree.TypeInsnNode;
import org.objectweb.asm.tree.VarInsnNode;
import org.objectweb.asm.tree.analysis.Analyzer;
import org.objectweb.asm.tree.analysis.AnalyzerException;
import org.objectweb.asm.tree.analysis.BasicInterpreter;
import org.objectweb.asm.tree.analysis.BasicValue;
import org.objectweb.asm.tree.analysis.BasicVerifier;
import org.objectweb.asm.tree.analysis.Frame;

/**
 * Outlines the code mixins add to instance-field initializers and already-run static initializers, including
 * replaying {@code @WrapOperation} wrappers around static-field initializers that already executed.
 *
 * @agent claude-fable-5-2
 * @agent claude-opus-5-5
 */
final class Initializers {

    private static final String OPERATION = "com/llamalad7/mixinextras/injector/wrapoperation/Operation";

    private final Outliner outliner;

    private Initializers(Outliner outliner) {
        this.outliner = outliner;
    }

    /**
     * An object that existed before the mixins never ran the initializers of the fields they add, which Mixin put
     * into every constructor that calls super, nor the handlers they inject at its end. Each initializer that only
     * reads the object, and each such handler that sets an added field without reading the constructor's arguments,
     * becomes a companion method from the object to the value, which Linker runs on the first read instead.
     */
    static void fields(Outliner outliner, ClassNode mixed) {
        new Initializers(outliner).initializeFields(mixed);
    }

    /**
     * The class has run its static initializer. Mixin appends to it, so what it appended becomes a method
     * for the loader to run once. A call it wraps whose value went into a field of the class has run already: the
     * wrap runs then with the field's value as what the call returned, see {@link #unwrap}.
     */
    static void staticInitializer(Outliner outliner, @Nullable MethodNode before, MethodNode after, ClassNode mixed) {
        new Initializers(outliner).initialize(before, after, mixed);
    }

    private void initializeFields(ClassNode mixed) {
        Set<String> existing = new HashSet<>();
        outliner.baseline.fields.forEach(field -> existing.add(field.name + field.desc));
        for (MethodNode constructor : mixed.methods) {
            int cut = constructor.name.equals("<init>") ? Constructors.superCall(constructor) : -1;
            if (cut < 0 || ((MethodInsnNode) constructor.instructions.get(cut)).owner.equals(mixed.name)) {
                continue;
            }
            AbstractInsnNode[] code = constructor.instructions.toArray();
            // Mixin puts them after the last constructor call of the class or its superclass, which is later than the
            // super call when the constructor makes another object of the class, as NeoForge's Pack does.
            int start = cut + 1;
            for (int i = code.length - 1; i > cut; i--) {
                if (code[i] instanceof MethodInsnNode call
                        && call.getOpcode() == Opcodes.INVOKESPECIAL
                        && call.name.equals("<init>")
                        && (call.owner.equals(mixed.name) || call.owner.equals(mixed.superName))) {
                    start = i + 1;
                    break;
                }
            }
            for (int i = start; i < code.length; i++) {
                // Each initializer is the object, its value and the put; the class's own come along in between.
                if (code[i] instanceof FieldInsnNode put
                        && put.getOpcode() == Opcodes.PUTFIELD
                        && put.owner.equals(mixed.name)) {
                    MethodNode value = existing.contains(put.name + put.desc) || outliner.fields.containsKey(put.name)
                            ? null : fieldValue(constructor, code, start, i, put);
                    if (value != null) {
                        outliner.fields.put(put.name, value.name);
                    }
                    start = i + 1;
                }
            }
            for (int i = cut + 1; i < code.length; i++) {
                if (code[i] instanceof MethodInsnNode call && call.owner.equals(mixed.name)) {
                    handlerFields(mixed, call, existing);
                }
            }
            // Mixin puts the same initializers into every constructor that calls super.
            return;
        }
    }

    private void handlerFields(ClassNode mixed, MethodInsnNode call, Set<String> existing) {
        Type[] arguments = Type.getArgumentTypes(call.desc);
        if (!call.name.startsWith("handler$") || arguments.length == 0
                || !arguments[arguments.length - 1].getInternalName()
                        .equals("org/spongepowered/asm/mixin/injection/callback/CallbackInfo")) {
            return;
        }
        MethodNode handler = mixed.methods.stream()
                .filter(method -> method.name.equals(call.name) && method.desc.equals(call.desc))
                .findFirst().orElse(null);
        if (handler == null || (handler.access & Opcodes.ACC_STATIC) != 0) {
            return;
        }
        int firstArgument = 1;
        int callbackInfo = 1;
        for (int i = 0; i < arguments.length - 1; i++) {
            callbackInfo += arguments[i].getSize();
        }
        List<FieldInsnNode> puts = new ArrayList<>();
        for (AbstractInsnNode instruction : handler.instructions) {
            if (instruction instanceof VarInsnNode variable && variable.var >= firstArgument
                    && variable.var < callbackInfo) {
                return;
            }
            if (instruction instanceof FieldInsnNode put && put.getOpcode() == Opcodes.PUTFIELD
                    && put.owner.equals(mixed.name) && !existing.contains(put.name + put.desc)
                    && !outliner.fields.containsKey(put.name)) {
                puts.add(put);
            }
        }
        for (FieldInsnNode put : puts) {
            if (outliner.fields.containsKey(put.name)) {
                continue;
            }
            MethodNode value = new MethodNode(Opcodes.ACC_PUBLIC | Opcodes.ACC_STATIC,
                    put.name + "$" + outliner.companion.methods.size(),
                    "(L" + outliner.baseline.name + ";)" + put.desc, null, null);
            value.instructions.add(new VarInsnNode(Opcodes.ALOAD, 0));
            for (int i = 0; i < arguments.length - 1; i++) {
                value.instructions.add(zero(arguments[i]));
            }
            String info = arguments[arguments.length - 1].getInternalName();
            value.instructions.add(new TypeInsnNode(Opcodes.NEW, info));
            value.instructions.add(new InsnNode(Opcodes.DUP));
            value.instructions.add(new LdcInsnNode("<init>"));
            value.instructions.add(new InsnNode(Opcodes.ICONST_0));
            value.instructions.add(new MethodInsnNode(Opcodes.INVOKESPECIAL, info, "<init>", "(Ljava/lang/String;Z)V"));
            value.instructions.add(call.clone(Map.of()));
            value.instructions.add(new VarInsnNode(Opcodes.ALOAD, 0));
            value.instructions.add(new FieldInsnNode(Opcodes.GETFIELD, put.owner, put.name, put.desc));
            value.instructions.add(new InsnNode(Type.getType(put.desc).getOpcode(Opcodes.IRETURN)));
            value.maxStack = callbackInfo + 4;
            value.maxLocals = 1;
            value = outliner.recompute(value);
            outliner.companion.methods.add(value);
            outliner.fields.put(put.name, value.name);
        }
    }

    private static AbstractInsnNode zero(Type type) {
        return switch (type.getSort()) {
            case Type.LONG -> new InsnNode(Opcodes.LCONST_0);
            case Type.FLOAT -> new InsnNode(Opcodes.FCONST_0);
            case Type.DOUBLE -> new InsnNode(Opcodes.DCONST_0);
            case Type.OBJECT, Type.ARRAY -> new InsnNode(Opcodes.ACONST_NULL);
            default -> new InsnNode(Opcodes.ICONST_0);
        };
    }

    /** The code from {@code start} to the put as a method, null when it does more than compute from the object. */
    private @Nullable MethodNode fieldValue(
            MethodNode constructor, AbstractInsnNode[] code, int start, int put, FieldInsnNode field) {
        while (start < put && code[start].getOpcode() < 0) {
            start++;
        }
        if (!(code[start] instanceof VarInsnNode receiver
                && receiver.getOpcode() == Opcodes.ALOAD
                && receiver.var == 0)) {
            return null;
        }
        Map<LabelNode, LabelNode> labels = new HashMap<>();
        for (int i = start; i < put; i++) {
            if (code[i] instanceof LabelNode label) {
                labels.put(label, new LabelNode());
            }
        }
        MethodNode value = new MethodNode(Opcodes.ACC_PUBLIC | Opcodes.ACC_STATIC,
                field.name + "$" + outliner.companion.methods.size(),
                "(L" + outliner.baseline.name + ";)" + field.desc, null, null);
        for (int i = start + 1; i < put; i++) {
            AbstractInsnNode instruction = code[i];
            boolean isForeign = switch (instruction) {
                case VarInsnNode variable -> variable.getOpcode() != Opcodes.ALOAD || variable.var != 0;
                case IincInsnNode _ -> true;
                case FieldInsnNode other ->
                        other.getOpcode() == Opcodes.PUTFIELD || other.getOpcode() == Opcodes.PUTSTATIC;
                case JumpInsnNode jump -> !labels.containsKey(jump.label);
                case TableSwitchInsnNode _, LookupSwitchInsnNode _ -> true;
                default -> instruction.getOpcode() >= Opcodes.IRETURN && instruction.getOpcode() <= Opcodes.RETURN
                        || instruction.getOpcode() == Opcodes.ATHROW;
            };
            if (isForeign) {
                return null;
            }
            if (!(instruction instanceof FrameNode) && !(instruction instanceof LineNumberNode)) {
                value.instructions.add(instruction.clone(labels));
            }
        }
        for (TryCatchBlockNode block : constructor.tryCatchBlocks) {
            if (labels.containsKey(block.start) || labels.containsKey(block.handler)) {
                return null;
            }
        }
        value.instructions.add(new InsnNode(Type.getType(field.desc).getOpcode(Opcodes.IRETURN)));
        value.maxStack = constructor.maxStack;
        value.maxLocals = 1;
        try {
            new Analyzer<>(new BasicVerifier()).analyze(outliner.companion.name, value);
        } catch (AnalyzerException _) {
            // The class's own code between two initializers came along, and it does not compute a value alone.
            return null;
        }
        // The frames of the constructor have the object under every value, which the method does not.
        value = outliner.recompute(value);
        outliner.companion.methods.add(value);
        return value;
    }

    private void initialize(@Nullable MethodNode before, MethodNode after, ClassNode mixed) {
        int start = 0;
        InsnList replays = new InsnList();
        if (before != null) {
            if (Outliner.code(before, 0, before.instructions.size())
                    .equals(Outliner.code(after, 0, after.instructions.size()))) {
                return;
            }
            after = unwrap(mixed, after, replays);
            // What ran is everything before the return the baseline ends with; Mixin has to have kept it.
            int end = before.instructions.size() - 1;
            while (end > 0 && before.instructions.get(end).getOpcode() != Opcodes.RETURN) {
                end--;
            }
            int ran = 0;
            for (int i = 0; i < end; i++) {
                ran += before.instructions.get(i).getOpcode() >= 0 ? 1 : 0;
            }
            for (; start < after.instructions.size() && ran > 0; start++) {
                ran -= after.instructions.get(start).getOpcode() >= 0 ? 1 : 0;
            }
            if (!Outliner.code(before, 0, end).equals(Outliner.code(after, 0, start))) {
                // shortcut: what the mixins append is dropped along with what they changed; tell the two apart once
                // a mod needs both
                outliner.skipped.add("a change to the static initializer of "
                        + outliner.baseline.name.replace('/', '.') + ", which has already run");
                return;
            }
        }
        MethodNode appended = new MethodNode(Opcodes.ACC_PUBLIC | Opcodes.ACC_STATIC, "initialize", "()V", null, null);
        appended.maxStack = after.maxStack;
        appended.maxLocals = after.maxLocals;
        Outliner.copy(after, start, appended, outliner.baseline.name.replace('/', '.'));
        appended.instructions.insert(replays);
        for (AbstractInsnNode instruction : appended.instructions) {
            // Only the class's own static initializer may set its final fields, and compiled code may have their
            // values built in.
            if (instruction instanceof FieldInsnNode put
                    && put.getOpcode() == Opcodes.PUTSTATIC
                    && put.owner.equals(outliner.baseline.name)
                    && outliner.baseline.fields.stream().anyMatch(
                            field -> field.name.equals(put.name) && (field.access & Opcodes.ACC_FINAL) != 0)) {
                throw new UnsupportedOperationException("code a mixin appends to the static initializer of "
                        + outliner.baseline.name.replace('/', '.') + " sets its final field " + put.name);
            }
        }
        // The frames Mixin computed carry the local variables of the part that stays behind.
        appended = outliner.recompute(appended);
        appended.name = "initialize$"
                + Integer.toHexString(Outliner.code(appended, 0, appended.instructions.size()).hashCode());
        outliner.companion.methods.add(appended);
        outliner.initializer = appended.name;
    }

    /**
     * The static initializer with each call that a mixin wraps and whose value goes into a field of the class put
     * back, as it ran. For each, {@code replays} gets the code that computes the call's arguments and the wrap's
     * handler, with an operation that answers the field's value: a handler that changes what the call made changes
     * what the game holds, as Fabric API's handlers of the payload codecs do.
     */
    private MethodNode unwrap(ClassNode mixed, MethodNode after, InsnList replays) {
        Frame<BasicValue>[] frames;
        try {
            frames = new Analyzer<>(new BasicInterpreter()).analyze(mixed.name, after);
        } catch (AnalyzerException _) {
            return after;
        }
        MethodNode unwrapped = new MethodNode(after.access, after.name, after.desc, null, null);
        unwrapped.maxStack = after.maxStack;
        unwrapped.maxLocals = after.maxLocals;
        Map<AbstractInsnNode, AbstractInsnNode> copies = new HashMap<>();
        Map<LabelNode, LabelNode> labels = new HashMap<>();
        AbstractInsnNode[] code = after.instructions.toArray();
        for (AbstractInsnNode instruction : code) {
            if (instruction instanceof LabelNode label) {
                labels.put(label, new LabelNode());
            }
        }
        for (TryCatchBlockNode block : after.tryCatchBlocks) {
            unwrapped.tryCatchBlocks.add(new TryCatchBlockNode(
                    labels.get(block.start), labels.get(block.end), labels.get(block.handler), block.type));
        }
        for (int i = 0; i < code.length; i++) {
            int handler = next(code, i);
            MethodInsnNode original = handler < 0 ? null : wrapped(mixed, code[i], code[handler]);
            int put = original == null ? -1 : stored(mixed, code, frames, handler);
            if (original == null || put < 0) {
                AbstractInsnNode copy = code[i].clone(labels);
                copies.put(code[i], copy);
                unwrapped.instructions.add(copy);
                continue;
            }
            int count = Type.getArgumentCount(original.desc);
            List<Integer> spilled = spilled(code, i, count);
            int first = spilled == null || spilled.isEmpty() ? i : spilled.getFirst();
            int base = frames[first] == null ? 0 : frames[first].getStackSize() - count;
            while (first > 0 && (frames[first] == null || frames[first].getStackSize() > base)) {
                first--;
            }
            int afterHandler = next(code, handler);
            boolean isDirect = afterHandler == put
                    || code[afterHandler].getOpcode() == Opcodes.CHECKCAST && next(code, afterHandler) == put;
            Type made = Type.getReturnType(original.desc);
            if (spilled == null || !isPure(code, first, i) || !isPure(code, handler + 1, put)
                    || !isDirect && made.getSort() < Type.ARRAY) {
                AbstractInsnNode copy = code[i].clone(labels);
                copies.put(code[i], copy);
                unwrapped.instructions.add(copy);
                continue;
            }
            InvokeDynamicInsnNode operation = (InvokeDynamicInsnNode) code[i];
            FieldInsnNode field = (FieldInsnNode) code[put];
            Handle bridge = (Handle) operation.bsmArgs[1];
            MethodNode value = new MethodNode(Opcodes.ACC_PUBLIC | Opcodes.ACC_STATIC,
                    "value$" + field.name + "$" + outliner.companion.methods.size(), bridge.getDesc(), null, null);
            if (isDirect) {
                value.instructions.add(new FieldInsnNode(Opcodes.GETSTATIC, field.owner, field.name, field.desc));
                box(Type.getType(field.desc), value.instructions);
            } else {
                outliner.companion.fields.add(new FieldNode(Opcodes.ACC_PUBLIC | Opcodes.ACC_STATIC,
                        "held$" + field.name, made.getDescriptor(), null, null));
                value.instructions.add(new FieldInsnNode(Opcodes.GETSTATIC, outliner.companion.name,
                        "held$" + field.name, made.getDescriptor()));
            }
            value.instructions.add(new InsnNode(Opcodes.ARETURN));
            value = outliner.recompute(value);
            outliner.companion.methods.add(value);

            Map<LabelNode, LabelNode> sliced = new HashMap<>();
            for (int j = first; j < i; j++) {
                if (code[j] instanceof LabelNode label) {
                    sliced.put(label, new LabelNode());
                }
            }
            for (int j = first; j < i; j++) {
                if (!(code[j] instanceof LineNumberNode) && !(code[j] instanceof FrameNode)) {
                    replays.add(code[j].clone(sliced));
                }
            }
            Object[] arguments = operation.bsmArgs.clone();
            arguments[1] = new Handle(Opcodes.H_INVOKESTATIC, outliner.companion.name, value.name, value.desc, false);
            replays.add(new InvokeDynamicInsnNode(operation.name, operation.desc, operation.bsm, arguments));
            replays.add(code[handler].clone(Map.of()));
            replays.add(new InsnNode(Type.getReturnType(((MethodInsnNode) code[handler]).desc).getSize() == 2
                    ? Opcodes.POP2 : Opcodes.POP));

            spilled.forEach(index -> unwrapped.instructions.remove(copies.get(code[index])));
            unwrapped.instructions.add(original.clone(Map.of()));
            i = handler;
        }
        return unwrapped;
    }

    /** The index of the next instruction after {@code i} that is not a label, line or frame, else -1. */
    private static int next(AbstractInsnNode[] code, int i) {
        for (int j = i + 1; j < code.length; j++) {
            if (code[j].getOpcode() >= 0) {
                return j;
            }
        }
        return -1;
    }

    /**
     * The indexes of the stores and loads right before {@code operation} that move a call's {@code count} arguments
     * through variables, in order; empty when there are none, null when the code before it is not that.
     */
    private static @Nullable List<Integer> spilled(AbstractInsnNode[] code, int operation, int count) {
        List<Integer> found = new ArrayList<>();
        for (int i = operation - 1; i >= 0 && found.size() < 2 * count; i--) {
            if (code[i].getOpcode() < 0) {
                continue;
            }
            boolean isLoad = found.size() < count;
            if (!(code[i] instanceof VarInsnNode variable)
                    || (variable.getOpcode() >= Opcodes.ISTORE) == isLoad) {
                return found.isEmpty() ? List.of() : null;
            }
            found.addFirst(i);
        }
        return found.size() == 2 * count ? found : found.isEmpty() ? List.of() : null;
    }

    /**
     * The index of the put into a static field of the class that ends the statement whose value {@code handler}
     * computes, else -1.
     */
    private static int stored(ClassNode mixed, AbstractInsnNode[] code, Frame<BasicValue>[] frames, int handler) {
        for (int i = next(code, handler); i >= 0; i = next(code, i)) {
            int after = next(code, i);
            if (after >= 0 && frames[after] != null && frames[after].getStackSize() == 0) {
                return code[i] instanceof FieldInsnNode field && field.getOpcode() == Opcodes.PUTSTATIC
                        && field.owner.equals(mixed.name) ? i : -1;
            }
        }
        return -1;
    }

    /**
     * The call a MixinExtras operation made of {@code operation} stands for, when the handler after it is called
     * with the call's arguments and the operation; else null.
     */
    private static @Nullable MethodInsnNode wrapped(ClassNode mixed, AbstractInsnNode operation, AbstractInsnNode handler) {
        if (!(operation instanceof InvokeDynamicInsnNode dynamic
                && Type.getArgumentCount(dynamic.desc) == 0
                && Type.getReturnType(dynamic.desc).getInternalName().equals(OPERATION)
                && dynamic.bsmArgs.length > 1 && dynamic.bsmArgs[1] instanceof Handle bridge
                && handler instanceof MethodInsnNode call
                && call.getOpcode() == Opcodes.INVOKESTATIC && call.owner.equals(mixed.name))) {
            return null;
        }
        Type[] handled = Type.getArgumentTypes(call.desc);
        if (handled.length == 0 || !handled[handled.length - 1].getInternalName().equals(OPERATION)) {
            return null;
        }
        Type[] arguments = Arrays.copyOf(handled, handled.length - 1);
        MethodNode body = mixed.methods.stream()
                .filter(method -> method.name.equals(bridge.getName()) && method.desc.equals(bridge.getDesc()))
                .findFirst().orElse(null);
        if (body == null) {
            return null;
        }
        for (AbstractInsnNode instruction : body.instructions) {
            if (instruction instanceof MethodInsnNode original && original.getOpcode() == Opcodes.INVOKESTATIC
                    && Arrays.equals(Type.getArgumentTypes(original.desc), arguments)) {
                return original;
            }
        }
        return null;
    }

    /** Whether the code from {@code start} to {@code end} only computes values: it sets nothing and jumps nowhere. */
    private static boolean isPure(AbstractInsnNode[] code, int start, int end) {
        for (int i = start; i < end; i++) {
            int opcode = code[i].getOpcode();
            if (opcode == Opcodes.PUTSTATIC || opcode == Opcodes.PUTFIELD || code[i] instanceof JumpInsnNode
                    || code[i] instanceof TableSwitchInsnNode || code[i] instanceof LookupSwitchInsnNode
                    || opcode >= Opcodes.IRETURN && opcode <= Opcodes.RETURN || opcode == Opcodes.ATHROW) {
                return false;
            }
        }
        return true;
    }

    private static void box(Type type, InsnList code) {
        if (type.getSort() < Type.ARRAY) {
            Type boxed = switch (type.getSort()) {
                case Type.BOOLEAN -> Type.getType(Boolean.class);
                case Type.CHAR -> Type.getType(Character.class);
                case Type.BYTE -> Type.getType(Byte.class);
                case Type.SHORT -> Type.getType(Short.class);
                case Type.INT -> Type.getType(Integer.class);
                case Type.FLOAT -> Type.getType(Float.class);
                case Type.LONG -> Type.getType(Long.class);
                default -> Type.getType(Double.class);
            };
            code.add(new MethodInsnNode(Opcodes.INVOKESTATIC, boxed.getInternalName(), "valueOf",
                    Type.getMethodDescriptor(boxed, type), false));
        }
    }
}

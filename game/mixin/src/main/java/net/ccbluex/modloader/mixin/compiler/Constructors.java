package net.ccbluex.modloader.mixin.compiler;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeSet;
import org.jspecify.annotations.Nullable;
import org.objectweb.asm.Handle;
import org.objectweb.asm.Opcodes;
import org.objectweb.asm.Type;
import org.objectweb.asm.tree.AbstractInsnNode;
import org.objectweb.asm.tree.ClassNode;
import org.objectweb.asm.tree.FieldInsnNode;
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
import org.objectweb.asm.tree.MultiANewArrayInsnNode;
import org.objectweb.asm.tree.TableSwitchInsnNode;
import org.objectweb.asm.tree.TryCatchBlockNode;
import org.objectweb.asm.tree.TypeInsnNode;
import org.objectweb.asm.tree.VarInsnNode;
import org.objectweb.asm.tree.analysis.Analyzer;
import org.objectweb.asm.tree.analysis.AnalyzerException;
import org.objectweb.asm.tree.analysis.BasicInterpreter;
import org.objectweb.asm.tree.analysis.BasicValue;
import org.objectweb.asm.tree.analysis.Frame;

/**
 * Splits a mixed constructor across its {@code super(...)} / {@code this(...)} call: the prefix stays in the
 * redefined class, rewritten if mixins changed it, and the initialized body runs in the companion with any locals
 * stored before the call passed along.
 *
 * @agent claude-fable-5-2
 * @agent claude-opus-5-5
 * @agent deepseek-v4.1-flash-free
 * @agent qwen-4-max
 * @agent gemini-4-neon
 */
final class Constructors {

    /**
     * A constructor prefix copied into the baseline before mutating it, so a failure leaves the baseline untouched.
     *
     * @agent gemini-4-neon
     */
    private record Prefix(InsnList instructions, List<TryCatchBlockNode> tryCatchBlocks) {
    }

    private final Outliner outliner;

    private Constructors(Outliner outliner) {
        this.outliner = outliner;
    }

    /**
     * A constructor has to call its super constructor itself. What follows that call runs on an initialized
     * object like any method, so that part moves.
     */
    static MethodNode split(Outliner outliner, MethodNode before, MethodNode after, Set<String> existingFields) {
        return new Constructors(outliner).splitConstructor(before, after, existingFields);
    }

    /** Index of the call that initializes {@code this}, skipping the constructors of objects made for its arguments. */
    static int superCall(MethodNode constructor) {
        int open = 0;
        AbstractInsnNode[] instructions = constructor.instructions.toArray();
        for (int i = 0; i < instructions.length; i++) {
            if (instructions[i].getOpcode() == Opcodes.NEW) {
                open++;
            } else if (instructions[i] instanceof MethodInsnNode call && call.name.equals("<init>") && open-- == 0) {
                return i;
            }
        }
        return -1;
    }

    private MethodNode splitConstructor(MethodNode before, MethodNode after, Set<String> existingFields) {
        int beforeCut = superCall(before);
        int afterCut = superCall(after);
        String where = outliner.baseline.name.replace('/', '.');
        if (beforeCut < 0 || afterCut < 0) {
            throw new UnsupportedOperationException(
                    "a mixin changes a constructor of " + where + " that has no super call");
        }
        boolean isPrefixSame = Outliner.code(before, 0, beforeCut + 1).equals(Outliner.code(after, 0, afterCut + 1));
        Prefix replacedPrefix = isPrefixSame ? null : buildPrefix(after, afterCut, existingFields, where);
        MethodNode rest = outliner.move(after, "init", new InsnList(), new ArrayList<>());
        Outliner.copy(after, afterCut + 1, rest, where);

        Map<Integer, Type> live = null;
        if (hasStoreBeforeSuper(after, afterCut)) {
            List<Integer> nullSlots = new ArrayList<>();
            live = liveLocals(after, afterCut, where, nullSlots);
            rest = passLiveLocals(rest, after.maxLocals, live, nullSlots);
        }

        if (replacedPrefix != null) {
            before.instructions = replacedPrefix.instructions();
            before.tryCatchBlocks = replacedPrefix.tryCatchBlocks();
        } else {
            AbstractInsnNode[] prefix = before.instructions.toArray();
            for (int i = prefix.length - 1; i > beforeCut; i--) {
                before.instructions.remove(prefix[i]);
            }
            before.tryCatchBlocks.removeIf(block -> !before.instructions.contains(block.start)
                    || !before.instructions.contains(block.end) || !before.instructions.contains(block.handler));
        }
        before.maxStack = Math.max(before.maxStack, after.maxStack);
        before.maxLocals = Math.max(before.maxLocals, after.maxLocals);
        if (live == null) {
            outliner.call(before, rest);
        } else {
            callLive(before, rest, live);
        }
        return before;
    }

    private static boolean hasStoreBeforeSuper(MethodNode constructor, int cut) {
        AbstractInsnNode[] code = constructor.instructions.toArray();
        for (int i = 0; i <= cut; i++) {
            int opcode = code[i].getOpcode();
            if (code[i] instanceof IincInsnNode || opcode >= Opcodes.ISTORE && opcode <= Opcodes.ASTORE) {
                return true;
            }
        }
        return false;
    }

    /**
     * Local variables read after the super call with their types immediately after it. Slots guaranteed to hold
     * {@code null} go into {@code nullSlots} so the moved body initializes them with {@code aconst_null} instead
     * of losing their null type behind {@code Object}.
     */
    private Map<Integer, Type> liveLocals(
            MethodNode constructor, int cut, String where, List<Integer> nullSlots) {
        AbstractInsnNode[] code = constructor.instructions.toArray();
        Set<Integer> readAfter = new TreeSet<>();
        for (int i = cut + 1; i < code.length; i++) {
            if (code[i] instanceof IincInsnNode increment) {
                readAfter.add(increment.var);
            } else if (code[i] instanceof VarInsnNode load
                    && load.getOpcode() >= Opcodes.ILOAD && load.getOpcode() <= Opcodes.ALOAD) {
                readAfter.add(load.var);
            }
        }
        if (readAfter.isEmpty()) {
            return Map.of();
        }
        Frame<BasicValue>[] frames;
        try {
            frames = new Analyzer<>(new PreciseInterpreter()).analyze(outliner.baseline.name, constructor);
        } catch (AnalyzerException _) {
            throw new UnsupportedOperationException(
                    "a constructor of " + where + " keeps a local variable across its super call");
        }
        Frame<BasicValue> afterSuper = cut + 1 < frames.length ? frames[cut + 1] : null;
        if (afterSuper == null) {
            throw new UnsupportedOperationException(
                    "a constructor of " + where + " keeps a local variable across its super call");
        }
        Map<Integer, Type> live = new LinkedHashMap<>();
        for (int slot : readAfter) {
            BasicValue value = afterSuper.getLocal(slot);
            Type type = value == null ? null : value.getType();
            if (type == null) {
                continue;
            }
            if (BasicInterpreter.NULL_TYPE.equals(type)) {
                nullSlots.add(slot);
            } else {
                if (!isTypeGameVisible(type)) {
                    throw new UnsupportedOperationException(
                            "a constructor of " + where + " keeps a local variable across its super call");
                }
                live.put(slot, type);
            }
        }
        return live;
    }

    /**
     * Gives the moved part its live locals as arguments and copies them into their shifted original slots,
     * preserving relative slot layout if the body later reuses slots for two-word values.
     */
    private MethodNode passLiveLocals(
            MethodNode rest, int originalMaxLocals, Map<Integer, Type> live, List<Integer> nullSlots) {
        StringBuilder desc = new StringBuilder("(");
        int paramSlots = 0;
        for (Type type : live.values()) {
            desc.append(type.getDescriptor());
            paramSlots += type.getSize();
        }
        desc.append(")V");
        if (paramSlots > 0) {
            for (AbstractInsnNode instruction : rest.instructions) {
                if (instruction instanceof VarInsnNode variable) {
                    variable.var += paramSlots;
                } else if (instruction instanceof IincInsnNode increment) {
                    increment.var += paramSlots;
                }
            }
        }
        InsnList prologue = new InsnList();
        for (int nullSlot : nullSlots) {
            prologue.add(new InsnNode(Opcodes.ACONST_NULL));
            prologue.add(new VarInsnNode(Opcodes.ASTORE, nullSlot + paramSlots));
        }
        int param = 0;
        for (Map.Entry<Integer, Type> entry : live.entrySet()) {
            Type type = entry.getValue();
            prologue.add(new VarInsnNode(type.getOpcode(Opcodes.ILOAD), param));
            prologue.add(new VarInsnNode(type.getOpcode(Opcodes.ISTORE), entry.getKey() + paramSlots));
            param += type.getSize();
        }
        rest.instructions.insert(prologue);
        rest.desc = desc.toString();
        rest.maxLocals = originalMaxLocals + paramSlots;
        rest.maxStack = Math.max(rest.maxStack, 2);
        MethodNode computed = outliner.recompute(rest);
        outliner.companion.methods.set(outliner.companion.methods.indexOf(rest), computed);
        return computed;
    }

    /** Appends a call of the companion method with the live locals after the super call. */
    private void callLive(MethodNode method, MethodNode moved, Map<Integer, Type> live) {
        method.localVariables = null;
        method.visibleLocalVariableAnnotations = null;
        method.invisibleLocalVariableAnnotations = null;
        int stack = 0;
        for (Map.Entry<Integer, Type> entry : live.entrySet()) {
            Type type = entry.getValue();
            method.instructions.add(new VarInsnNode(type.getOpcode(Opcodes.ILOAD), entry.getKey()));
            stack += type.getSize();
        }
        method.instructions.add(new InvokeDynamicInsnNode(
                moved.name, moved.desc, Rewriter.LINK, "companion", outliner.companion.name.replace('/', '.')));
        method.instructions.add(new InsnNode(Opcodes.RETURN));
        method.maxStack = Math.max(method.maxStack, Math.max(stack, 2));
    }

    /**
     * Keeps the exact class of a value where the code's paths meet, so a stored local keeps its type.
     *
     * @agent qwen-4-max
     * @agent gemini-4-neon
     */
    private final class PreciseInterpreter extends BasicInterpreter {
        PreciseInterpreter() {
            super(Opcodes.ASM9);
        }

        @Override
        public BasicValue newValue(@Nullable Type type) {
            if (type != null && (type.getSort() == Type.OBJECT || type.getSort() == Type.ARRAY)) {
                return new BasicValue(type);
            }
            return super.newValue(type);
        }

        @Override
        public BasicValue binaryOperation(AbstractInsnNode insn, BasicValue value1, BasicValue value2)
                throws AnalyzerException {
            if (insn.getOpcode() == Opcodes.AALOAD && value1.getType() != null
                    && value1.getType().getSort() == Type.ARRAY) {
                return newValue(Type.getType(value1.getType().getDescriptor().substring(1)));
            }
            return super.binaryOperation(insn, value1, value2);
        }

        @Override
        public BasicValue merge(BasicValue first, BasicValue second) {
            if (first.equals(second)) {
                return first;
            }
            Type a = first.getType();
            Type b = second.getType();
            if (a != null && b != null) {
                boolean aRef = a.getSort() == Type.OBJECT || a.getSort() == Type.ARRAY;
                boolean bRef = b.getSort() == Type.OBJECT || b.getSort() == Type.ARRAY;
                if (aRef && bRef) {
                    if (NULL_TYPE.equals(a)) {
                        return second;
                    }
                    if (NULL_TYPE.equals(b)) {
                        return first;
                    }
                    if (a.getSort() == Type.OBJECT && b.getSort() == Type.OBJECT) {
                        String name = a.getInternalName();
                        String other = b.getInternalName();
                        while (name != null) {
                            if (outliner.classes.isSubclass(other, name)) {
                                return new BasicValue(Type.getObjectType(name));
                            }
                            ClassNode node = outliner.classes.get(name);
                            name = node == null || (node.access & Opcodes.ACC_INTERFACE) != 0 ? null : node.superName;
                        }
                    }
                    return BasicValue.REFERENCE_VALUE;
                }
            }
            return super.merge(first, second);
        }
    }

    /**
     * Builds the replacement prefix up to the super call without mutating {@code before}, rewriting calls to
     * mixin-added static members on the baseline through {@code Bridge.link}.
     */
    private Prefix buildPrefix(MethodNode after, int cut, Set<String> existingFields, String where) {
        AbstractInsnNode[] code = after.instructions.toArray();
        Map<LabelNode, LabelNode> labels = new HashMap<>();
        for (int i = 0; i <= cut; i++) {
            if (code[i] instanceof LabelNode label) {
                labels.put(label, new LabelNode());
            }
        }
        List<TryCatchBlockNode> tryCatchBlocks = new ArrayList<>();
        for (TryCatchBlockNode block : after.tryCatchBlocks) {
            boolean hasStart = labels.containsKey(block.start);
            boolean hasEnd = labels.containsKey(block.end);
            boolean hasHandler = labels.containsKey(block.handler);
            if (hasStart != hasEnd || hasStart != hasHandler) {
                throw new UnsupportedOperationException(
                        "a try block in " + where + " spans code a mixin changes before a super call");
            }
            if (hasStart) {
                if (block.type != null && !isGameVisible(block.type)) {
                    throw new UnsupportedOperationException(
                            "a mixin changes a constructor of " + where + " before its super call");
                }
                tryCatchBlocks.add(new TryCatchBlockNode(
                        labels.get(block.start), labels.get(block.end), labels.get(block.handler), block.type));
            }
        }
        InsnList instructions = new InsnList();
        for (int i = 0; i <= cut; i++) {
            AbstractInsnNode instruction = code[i];
            switch (instruction) {
                case LineNumberNode line -> {
                    if (labels.containsKey(line.start)) {
                        instructions.add(line.clone(labels));
                    }
                }
                case LabelNode _ -> instructions.add(instruction.clone(labels));
                case FrameNode frame -> {
                    if (!isFrameGameVisible(frame, labels)) {
                        throw new UnsupportedOperationException(
                                "a mixin changes a constructor of " + where + " before its super call");
                    }
                    instructions.add(frame.clone(labels));
                }
                case JumpInsnNode jump -> {
                    if (!labels.containsKey(jump.label)) {
                        throw new UnsupportedOperationException(
                                "code a mixin changes in " + where + " jumps past a super call");
                    }
                    instructions.add(jump.clone(labels));
                }
                case TableSwitchInsnNode table -> {
                    if (!labels.containsKey(table.dflt) || !labels.keySet().containsAll(table.labels)) {
                        throw new UnsupportedOperationException(
                                "code a mixin changes in " + where + " jumps past a super call");
                    }
                    instructions.add(table.clone(labels));
                }
                case LookupSwitchInsnNode lookup -> {
                    if (!labels.containsKey(lookup.dflt) || !labels.keySet().containsAll(lookup.labels)) {
                        throw new UnsupportedOperationException(
                                "code a mixin changes in " + where + " jumps past a super call");
                    }
                    instructions.add(lookup.clone(labels));
                }
                case MethodInsnNode call -> {
                    if (!areDescriptorTypesGameVisible(call.desc)) {
                        throw new UnsupportedOperationException(
                                "a mixin changes a constructor of " + where + " before its super call");
                    }
                    if (call.owner.equals(outliner.baseline.name)) {
                        MethodNode moved = outliner.added.get(call.name + call.desc);
                        if (moved != null) {
                            if (call.getOpcode() != Opcodes.INVOKESTATIC) {
                                throw new UnsupportedOperationException(
                                        "a mixin changes a constructor of " + where + " before its super call");
                            }
                            instructions.add(new InvokeDynamicInsnNode(moved.name, call.desc, Rewriter.LINK,
                                    "companion", outliner.companion.name.replace('/', '.')));
                            break;
                        }
                    } else if (!isGameVisible(call.owner)) {
                        throw new UnsupportedOperationException(
                                "a mixin changes a constructor of " + where + " before its super call");
                    }
                    instructions.add(call.clone(labels));
                }
                case FieldInsnNode field -> {
                    if (!areDescriptorTypesGameVisible(field.desc)) {
                        throw new UnsupportedOperationException(
                                "a mixin changes a constructor of " + where + " before its super call");
                    }
                    if (field.owner.equals(outliner.baseline.name) && !existingFields.contains(field.name + field.desc)) {
                        if (field.getOpcode() == Opcodes.GETSTATIC) {
                            instructions.add(new InvokeDynamicInsnNode(field.name, "()" + field.desc, Rewriter.LINK,
                                    "getstatic", where));
                            break;
                        }
                        if (field.getOpcode() == Opcodes.PUTSTATIC) {
                            instructions.add(new InvokeDynamicInsnNode(field.name, "(" + field.desc + ")V",
                                    Rewriter.LINK, "putstatic", where));
                            break;
                        }
                        throw new UnsupportedOperationException(
                                "a mixin changes a constructor of " + where + " before its super call");
                    }
                    if (!isGameVisible(field.owner)) {
                        throw new UnsupportedOperationException(
                                "a mixin changes a constructor of " + where + " before its super call");
                    }
                    instructions.add(field.clone(labels));
                }
                case InvokeDynamicInsnNode dynamic -> {
                    if (!isInvokeDynamicGameVisible(dynamic)) {
                        throw new UnsupportedOperationException(
                                "a mixin changes a constructor of " + where + " before its super call");
                    }
                    instructions.add(dynamic.clone(labels));
                }
                case TypeInsnNode type -> {
                    if (!isGameVisible(type.desc)) {
                        throw new UnsupportedOperationException(
                                "a mixin changes a constructor of " + where + " before its super call");
                    }
                    instructions.add(type.clone(labels));
                }
                case MultiANewArrayInsnNode array -> {
                    if (!areDescriptorTypesGameVisible(array.desc)) {
                        throw new UnsupportedOperationException(
                                "a mixin changes a constructor of " + where + " before its super call");
                    }
                    instructions.add(array.clone(labels));
                }
                case LdcInsnNode ldc -> {
                    if (ldc.cst instanceof Type type && !isTypeGameVisible(type)) {
                        throw new UnsupportedOperationException(
                                "a mixin changes a constructor of " + where + " before its super call");
                    }
                    instructions.add(ldc.clone(labels));
                }
                default -> instructions.add(instruction.clone(labels));
            }
        }
        return new Prefix(instructions, tryCatchBlocks);
    }

    private boolean isInvokeDynamicGameVisible(InvokeDynamicInsnNode dynamic) {
        if (!areDescriptorTypesGameVisible(dynamic.desc)
                || !isGameVisible(dynamic.bsm.getOwner())
                || !areDescriptorTypesGameVisible(dynamic.bsm.getDesc())) {
            return false;
        }
        for (Object arg : dynamic.bsmArgs) {
            if (arg instanceof Handle handle) {
                if (!isGameVisible(handle.getOwner()) || !areDescriptorTypesGameVisible(handle.getDesc())) {
                    return false;
                }
                if (handle.getOwner().equals(outliner.baseline.name)
                        && outliner.added.containsKey(handle.getName() + handle.getDesc())) {
                    return false;
                }
            } else if (arg instanceof Type type && !isTypeGameVisible(type)) {
                return false;
            }
        }
        return true;
    }

    private boolean isFrameGameVisible(FrameNode frame, Map<LabelNode, LabelNode> labels) {
        return isFrameListGameVisible(frame.local, labels) && isFrameListGameVisible(frame.stack, labels);
    }

    private boolean isFrameListGameVisible(@Nullable List<Object> entries, Map<LabelNode, LabelNode> labels) {
        if (entries == null) {
            return true;
        }
        for (Object entry : entries) {
            if (entry instanceof String name && !isGameVisible(name)) {
                return false;
            }
            if (entry instanceof LabelNode label && !labels.containsKey(label)) {
                return false;
            }
        }
        return true;
    }

    private boolean areDescriptorTypesGameVisible(String descriptor) {
        return isTypeGameVisible(Type.getType(descriptor));
    }

    private boolean isTypeGameVisible(Type type) {
        return switch (type.getSort()) {
            case Type.METHOD -> {
                for (Type arg : type.getArgumentTypes()) {
                    if (!isTypeGameVisible(arg)) {
                        yield false;
                    }
                }
                yield isTypeGameVisible(type.getReturnType());
            }
            case Type.ARRAY -> isTypeGameVisible(type.getElementType());
            case Type.OBJECT -> isGameVisible(type.getInternalName());
            default -> true;
        };
    }

    private boolean isGameVisible(String internalName) {
        if (internalName.startsWith("[")) {
            return isTypeGameVisible(Type.getType(internalName));
        }
        return internalName.equals(outliner.baseline.name)
                || internalName.startsWith("java/")
                || internalName.startsWith("javax/")
                || internalName.startsWith("jdk/")
                || internalName.startsWith("sun/")
                || outliner.game.get(internalName) != null;
    }
}

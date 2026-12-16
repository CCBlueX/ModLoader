package net.ccbluex.modloader.mixin.compiler;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeSet;
import java.util.stream.Stream;
import org.jspecify.annotations.Nullable;
import org.objectweb.asm.ClassReader;
import org.objectweb.asm.ClassWriter;
import org.objectweb.asm.Handle;
import org.objectweb.asm.Opcodes;
import org.objectweb.asm.Type;
import org.objectweb.asm.tree.AbstractInsnNode;
import org.objectweb.asm.tree.AnnotationNode;
import org.objectweb.asm.tree.ClassNode;
import org.objectweb.asm.tree.FieldInsnNode;
import org.objectweb.asm.tree.FieldNode;
import org.objectweb.asm.tree.FrameNode;
import org.objectweb.asm.tree.IincInsnNode;
import org.objectweb.asm.tree.InsnList;
import org.objectweb.asm.tree.InsnNode;
import org.objectweb.asm.tree.IntInsnNode;
import org.objectweb.asm.tree.InvokeDynamicInsnNode;
import org.objectweb.asm.tree.JumpInsnNode;
import org.objectweb.asm.tree.LabelNode;
import org.objectweb.asm.tree.LineNumberNode;
import org.objectweb.asm.tree.LdcInsnNode;
import org.objectweb.asm.tree.LookupSwitchInsnNode;
import org.objectweb.asm.tree.MethodInsnNode;
import org.objectweb.asm.tree.MethodNode;
import org.objectweb.asm.tree.MultiANewArrayInsnNode;
import org.objectweb.asm.tree.RecordComponentNode;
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
 * Splits a mixed class into what the loaded class may become and a companion for the rest. A loaded class
 * keeps its fields, methods and interfaces; only method bodies may change. So a method the mixins changed
 * keeps its place and calls a static copy of its new body in the companion, and a method they added exists
 * only there.
 *
 * @agent claude-fable-5-2
 * @agent claude-opus-5-5
 * @agent deepseek-v4.1-flash-free
 * @agent qwen-4-max
 * @agent gemini-4-neon
 */
final class Outliner {

    private static final String OPERATION = "com/llamalad7/mixinextras/injector/wrapoperation/Operation";

    /**
     * @param target the baseline with its changed methods calling the companion
     * @param interfaces internal names of the interfaces the mixins add
     * @param methods name and descriptor of every method the mixins added, to the companion's
     * @param initializer companion method holding what the mixins add to the static initializer, or null
     * @param fields name of every instance field the mixins add with an initializer, to the companion method that
     *               computes its first value for an object
     * @param addedFields name of every field the mixins add
     * @param skipped what the mixins ask for that had to be left out, for the person loading the mod
     */
    record Outline(ClassNode target, ClassNode companion, List<String> interfaces, Map<String, MethodNode> methods,
            @Nullable String initializer, Map<String, String> fields, List<String> addedFields, List<String> skipped) {
    }

    /**
     * A field or method as {@link #names} tells them apart.
     *
     * @param mixin the mixin that merged a method, empty for a field and for the class's own
     * @agent claude-fable-5-2
     */
    private record Merged(String name, String desc, String mixin) {
    }

    private final ClassFiles classes;
    private final ClassFiles game;
    private final ClassNode baseline;
    private final ClassNode companion = new ClassNode();
    private final Map<String, MethodNode> added = new LinkedHashMap<>();
    private final Map<String, String> fields = new LinkedHashMap<>();
    private final List<String> skipped = new ArrayList<>();
    private @Nullable String initializer;

    private Outliner(ClassFiles classes, ClassFiles game, ClassNode baseline, String companionName) {
        this.classes = classes;
        this.game = game;
        this.baseline = baseline;
        companion.version = baseline.version;
        companion.access = Opcodes.ACC_PUBLIC | Opcodes.ACC_FINAL | Opcodes.ACC_SYNTHETIC;
        companion.name = companionName;
        companion.superName = "java/lang/Object";
        companion.sourceFile = baseline.sourceFile;
    }

    /**
     * @param classes class files of the game and the mods
     * @param game class files of the game, without the mods
     * @param baseline the class as the game defined it, read with expanded frames; its own Mixin may have changed it
     * @param mixed the same class after Mixin, read with expanded frames
     * @param isRelaxed whether a mod outside its own framework mixes into the class: then a change of a method that
     *                  a loaded class cannot take is left out, and the method stays as the game defined it
     * @throws UnsupportedOperationException when the mixins ask for what a loaded class cannot do
     */
    static Outline outline(ClassFiles classes, ClassFiles game, ClassNode baseline, ClassNode mixed,
            String companionName, boolean isRelaxed, boolean isInitialized) {
        Outliner outliner = new Outliner(classes, game, baseline, companionName);
        rename(baseline, mixed);
        outliner.initializeFields(mixed);
        Map<String, MethodNode> unchanged = new LinkedHashMap<>();
        baseline.methods.forEach(method -> unchanged.put(method.name + method.desc, method));
        Set<String> existingFields = new HashSet<>();
        baseline.fields.forEach(field -> existingFields.add(field.name + field.desc));
        // Move added methods to the companion first so a constructor prefix changed before super(...) can link to them.
        for (MethodNode method : mixed.methods) {
            if (unchanged.containsKey(method.name + method.desc) || method.name.equals("<clinit>")) {
                continue;
            }
            int moved = outliner.companion.methods.size();
            try {
                if (method.instructions.size() > 0) {
                    outliner.add(method);
                }
            } catch (UnsupportedOperationException e) {
                if (!isRelaxed) {
                    throw e;
                }
                outliner.companion.methods.subList(moved, outliner.companion.methods.size()).clear();
                outliner.skipped.add(e.getMessage());
            }
        }
        List<MethodNode> methods = new ArrayList<>();
        for (MethodNode method : mixed.methods) {
            MethodNode before = unchanged.remove(method.name + method.desc);
            int moved = outliner.companion.methods.size();
            try {
                if (method.name.equals("<clinit>") && (isInitialized || before == null)) {
                    outliner.initialize(before, method, mixed);
                    if (before != null) {
                        methods.add(before);
                    }
                } else if (before == null) {
                    // Handled above.
                } else if (code(before, 0, before.instructions.size())
                        .equals(code(method, 0, method.instructions.size()))) {
                    methods.add(before);
                } else if (method.name.equals("<init>")) {
                    methods.add(outliner.splitConstructor(before, method, existingFields));
                } else {
                    methods.add(outliner.trampoline(before,
                            outliner.move(method, method.name, method.instructions, method.tryCatchBlocks)));
                }
            } catch (UnsupportedOperationException e) {
                if (!isRelaxed) {
                    throw e;
                }
                // Each step refuses before it changes the method; what it moved already goes.
                outliner.companion.methods.subList(moved, outliner.companion.methods.size()).clear();
                outliner.skipped.add(e.getMessage());
                if (before != null) {
                    methods.add(before);
                }
            }
        }
        methods.addAll(unchanged.values());
        baseline.methods = methods;
        workAroundJdk8376185(baseline);

        List<String> interfaces = new ArrayList<>(mixed.interfaces);
        interfaces.removeAll(baseline.interfaces);
        List<String> addedFields = mixed.fields.stream()
                .filter(field -> !existingFields.contains(field.name + field.desc))
                .map(field -> field.name)
                .toList();
        return new Outline(baseline, outliner.companion, interfaces, outliner.added, outliner.initializer,
                outliner.fields, addedFields, outliner.skipped);
    }

    private static void workAroundJdk8376185(ClassNode redefined) {
        if (redefined.recordComponents != null) {
            for (RecordComponentNode component : redefined.recordComponents) {
                component.visibleTypeAnnotations = null;
                component.invisibleTypeAnnotations = null;
            }
        }
    }

    /**
     * An object that existed before the mixins never ran the initializers of the fields they add, which Mixin put
     * into every constructor that calls super, nor the handlers they inject at its end. Each initializer that only
     * reads the object, and each such handler that sets an added field without reading the constructor's arguments,
     * becomes a companion method from the object to the value, which Linker runs on the first read instead.
     */
    private void initializeFields(ClassNode mixed) {
        Set<String> existing = new HashSet<>();
        baseline.fields.forEach(field -> existing.add(field.name + field.desc));
        for (MethodNode constructor : mixed.methods) {
            int cut = constructor.name.equals("<init>") ? superCall(constructor) : -1;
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
                    MethodNode value = existing.contains(put.name + put.desc) || fields.containsKey(put.name) ? null
                            : fieldValue(constructor, code, start, i, put);
                    if (value != null) {
                        fields.put(put.name, value.name);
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
                    && !fields.containsKey(put.name)) {
                puts.add(put);
            }
        }
        for (FieldInsnNode put : puts) {
            if (fields.containsKey(put.name)) {
                continue;
            }
            MethodNode value = new MethodNode(Opcodes.ACC_PUBLIC | Opcodes.ACC_STATIC,
                    put.name + "$" + companion.methods.size(), "(L" + baseline.name + ";)" + put.desc, null, null);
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
            value = recompute(value);
            companion.methods.add(value);
            fields.put(put.name, value.name);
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
                field.name + "$" + companion.methods.size(), "(L" + baseline.name + ";)" + field.desc, null, null);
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
            new Analyzer<>(new BasicVerifier()).analyze(companion.name, value);
        } catch (AnalyzerException _) {
            // The class's own code between two initializers came along, and it does not compute a value alone.
            return null;
        }
        // The frames of the constructor have the object under every value, which the method does not.
        value = recompute(value);
        companion.methods.add(value);
        return value;
    }

    /**
     * Mixin names what it merges into a class after counters and the id of its run, so the members the game's own
     * Mixin merged into the loaded class have other names in {@code mixed}. Gives them back the loaded names, so
     * that code nobody changed compares equal and keeps reaching the loaded fields.
     */
    private static void rename(ClassNode loaded, ClassNode mixed) {
        Map<String, String> methods = names(
                loaded.methods.stream().map(method -> new Merged(method.name, method.desc, merger(method))).toList(),
                mixed.methods.stream().map(method -> new Merged(method.name, method.desc, merger(method))).toList());
        Map<String, String> fields = names(
                loaded.fields.stream().map(field -> new Merged(field.name, field.desc, "")).toList(),
                mixed.fields.stream().map(field -> new Merged(field.name, field.desc, "")).toList());
        if (methods.isEmpty() && fields.isEmpty()) {
            return;
        }
        mixed.methods.forEach(method -> method.name = methods.getOrDefault(method.name + method.desc, method.name));
        mixed.fields.forEach(field -> field.name = fields.getOrDefault(field.name + field.desc, field.name));
        for (MethodNode method : mixed.methods) {
            for (AbstractInsnNode instruction : method.instructions) {
                switch (instruction) {
                    case MethodInsnNode call when call.owner.equals(mixed.name) ->
                            call.name = methods.getOrDefault(call.name + call.desc, call.name);
                    case FieldInsnNode field when field.owner.equals(mixed.name) ->
                            field.name = fields.getOrDefault(field.name + field.desc, field.name);
                    case InvokeDynamicInsnNode dynamic -> {
                        for (int i = 0; i < dynamic.bsmArgs.length; i++) {
                            if (dynamic.bsmArgs[i] instanceof Handle handle && handle.getOwner().equals(mixed.name)) {
                                Map<String, String> names = handle.getTag() <= Opcodes.H_PUTSTATIC ? fields : methods;
                                dynamic.bsmArgs[i] = new Handle(handle.getTag(), handle.getOwner(),
                                        names.getOrDefault(handle.getName() + handle.getDesc(), handle.getName()),
                                        handle.getDesc(), handle.isInterface());
                            }
                        }
                    }
                    default -> {
                    }
                }
            }
        }
    }

    /**
     * For members only {@code mixed} has, by name and descriptor, the name of the one member only {@code loaded}
     * has that differs from it in the parts Mixin counts.
     */
    private static Map<String, String> names(List<Merged> loaded, List<Merged> mixed) {
        Map<Merged, List<String>> onlyLoaded = only(loaded, mixed);
        Map<String, String> names = new HashMap<>();
        only(mixed, loaded).forEach((key, name) -> {
            List<String> loadedName = onlyLoaded.get(key);
            if (name.size() == 1 && loadedName != null && loadedName.size() == 1 && !name.equals(loadedName)) {
                names.put(name.getFirst() + key.desc(), loadedName.getFirst());
            }
        });
        return names;
    }

    /**
     * The names of the members {@code others} lacks, by what they are without Mixin's counters; no name where
     * several are the same without them.
     */
    private static Map<Merged, List<String>> only(List<Merged> members, List<Merged> others) {
        Set<String> otherKeys = new HashSet<>();
        others.forEach(member -> otherKeys.add(member.name() + member.desc()));
        Map<Merged, List<String>> only = new HashMap<>();
        for (Merged member : members) {
            if (!otherKeys.contains(member.name() + member.desc())) {
                only.merge(new Merged(uncounted(member.name()), member.desc(), member.mixin()),
                        List.of(member.name()), (_, _) -> List.of());
            }
        }
        return only;
    }

    /** The name without the counters and the run id Mixin puts into handler, unique method and unique field names. */
    private static String uncounted(String name) {
        return name.replaceAll("\\$[a-z]{3,}[0-9a-f]{3,}\\$", "\\$")
                .replaceFirst("^(md|fd)[0-9a-f]+\\$(.+)\\$[0-9a-f]+$", "$1\\$$2")
                .replaceFirst("^(.+)_\\$md\\$[0-9a-f]+\\$[0-9a-f]+$", "$1_\\$md")
                .replaceFirst("^(.*mixinextras\\$.*?)(\\$\\d+)+$", "$1");
    }

    /** The mixin that merged the method, from the annotation Mixin leaves on it; empty for the class's own. */
    private static String merger(MethodNode method) {
        for (List<AnnotationNode> annotations : Arrays.asList(method.visibleAnnotations, method.invisibleAnnotations)) {
            for (AnnotationNode annotation : annotations == null ? List.<AnnotationNode>of() : annotations) {
                if (annotation.desc.equals("Lorg/spongepowered/asm/mixin/transformer/meta/MixinMerged;")) {
                    return String.valueOf(annotation.values.get(annotation.values.indexOf("mixin") + 1));
                }
            }
        }
        return "";
    }

    private void add(MethodNode method) {
        boolean isInherited = (method.access & (Opcodes.ACC_STATIC | Opcodes.ACC_PRIVATE)) == 0;
        ClassFiles.Member overridden = null;
        if (isInherited) {
            overridden = classes.method(baseline.superName, method.name, method.desc);
            for (String implemented : baseline.interfaces) {
                if (overridden == null) {
                    overridden = classes.method(implemented, method.name, method.desc);
                }
            }
        }
        if (overridden != null && (overridden.access() & (Opcodes.ACC_STATIC | Opcodes.ACC_PRIVATE)) == 0) {
            // The JVM dispatches by the methods a class has; one that is not there never gets the call.
            throw new UnsupportedOperationException("a mixin overrides "
                    + overridden.declaring().name.replace('/', '.') + "." + method.name + " in "
                    + baseline.name.replace('/', '.') + ", which a loaded class cannot take");
        }
        added.put(method.name + method.desc, move(method, method.name, method.instructions, method.tryCatchBlocks));
    }

    /** Puts a static copy of the method into the companion, with these instructions for its body. */
    private MethodNode move(
            MethodNode method, String name, InsnList instructions, List<TryCatchBlockNode> tryCatchBlocks) {
        boolean isStatic = (method.access & Opcodes.ACC_STATIC) != 0;
        MethodNode moved = new MethodNode(
                Opcodes.ACC_PUBLIC | Opcodes.ACC_STATIC
                        | (method.access & (Opcodes.ACC_SYNTHETIC | Opcodes.ACC_VARARGS)),
                name.replaceAll("[<>]", "") + "$" + companion.methods.size(),
                isStatic ? method.desc : "(L" + baseline.name + ";" + method.desc.substring(1),
                null,
                method.exceptions.toArray(String[]::new));
        moved.instructions = instructions;
        moved.tryCatchBlocks = tryCatchBlocks;
        moved.maxStack = method.maxStack;
        moved.maxLocals = method.maxLocals;
        companion.methods.add(moved);
        return moved;
    }

    /** Leaves the method in place with a body that only calls its copy in the companion. */
    private MethodNode trampoline(MethodNode method, MethodNode moved) {
        method.instructions = new InsnList();
        method.tryCatchBlocks = new ArrayList<>();
        call(method, moved);
        return method;
    }

    /** Appends a call of the companion method with the method's own arguments, and the return. */
    private void call(MethodNode method, MethodNode moved) {
        // The debug tables name labels of the body that is gone.
        method.localVariables = null;
        method.visibleLocalVariableAnnotations = null;
        method.invisibleLocalVariableAnnotations = null;
        int local = 0;
        if ((method.access & Opcodes.ACC_STATIC) == 0) {
            method.instructions.add(new VarInsnNode(Opcodes.ALOAD, local++));
        }
        for (Type argument : Type.getArgumentTypes(method.desc)) {
            method.instructions.add(new VarInsnNode(argument.getOpcode(Opcodes.ILOAD), local));
            local += argument.getSize();
        }
        method.instructions.add(new InvokeDynamicInsnNode(
                moved.name, moved.desc, Rewriter.LINK, "companion", companion.name.replace('/', '.')));
        method.instructions.add(new InsnNode(Type.getReturnType(method.desc).getOpcode(Opcodes.IRETURN)));
        method.maxStack = Math.max(method.maxStack, Math.max(local, 2));
        method.maxLocals = Math.max(method.maxLocals, local);
    }

    /**
     * A constructor prefix copied into the baseline before mutating it, so a failure leaves the baseline untouched.
     *
     * @agent gemini-4-neon
     */
    private record Prefix(InsnList instructions, List<TryCatchBlockNode> tryCatchBlocks) {
    }

    /**
     * A constructor has to call its super constructor itself. What follows that call runs on an initialized
     * object like any method, so that part moves.
     */
    private MethodNode splitConstructor(MethodNode before, MethodNode after, Set<String> existingFields) {
        int beforeCut = superCall(before);
        int afterCut = superCall(after);
        String where = baseline.name.replace('/', '.');
        if (beforeCut < 0 || afterCut < 0) {
            throw new UnsupportedOperationException(
                    "a mixin changes a constructor of " + where + " that has no super call");
        }
        boolean isPrefixSame = code(before, 0, beforeCut + 1).equals(code(after, 0, afterCut + 1));
        Prefix replacedPrefix = isPrefixSame ? null : buildPrefix(after, afterCut, existingFields, where);
        MethodNode rest = move(after, "init", new InsnList(), new ArrayList<>());
        copy(after, afterCut + 1, rest, where);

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
            call(before, rest);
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
            frames = new Analyzer<>(new PreciseInterpreter()).analyze(baseline.name, constructor);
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
        MethodNode computed = recompute(rest);
        companion.methods.set(companion.methods.indexOf(rest), computed);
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
                moved.name, moved.desc, Rewriter.LINK, "companion", companion.name.replace('/', '.')));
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
                            if (classes.isSubclass(other, name)) {
                                return new BasicValue(Type.getObjectType(name));
                            }
                            ClassNode node = classes.get(name);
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
                    if (call.owner.equals(baseline.name)) {
                        MethodNode moved = added.get(call.name + call.desc);
                        if (moved != null) {
                            if (call.getOpcode() != Opcodes.INVOKESTATIC) {
                                throw new UnsupportedOperationException(
                                        "a mixin changes a constructor of " + where + " before its super call");
                            }
                            instructions.add(new InvokeDynamicInsnNode(moved.name, call.desc, Rewriter.LINK,
                                    "companion", companion.name.replace('/', '.')));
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
                    if (field.owner.equals(baseline.name) && !existingFields.contains(field.name + field.desc)) {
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
                if (handle.getOwner().equals(baseline.name) && added.containsKey(handle.getName() + handle.getDesc())) {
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
        return internalName.equals(baseline.name)
                || internalName.startsWith("java/")
                || internalName.startsWith("javax/")
                || internalName.startsWith("jdk/")
                || internalName.startsWith("sun/")
                || game.get(internalName) != null;
    }

    /** Index of the call that initializes {@code this}, skipping the constructors of objects made for its arguments. */
    private static int superCall(MethodNode constructor) {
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

    /**
     * The class has run its static initializer. Mixin appends to it, so what it appended becomes a method
     * for the loader to run once. A call it wraps whose value went into a field of the class has run already: the
     * wrap runs then with the field's value as what the call returned, see {@link #unwrap}.
     */
    private void initialize(@Nullable MethodNode before, MethodNode after, ClassNode mixed) {
        int start = 0;
        InsnList replays = new InsnList();
        if (before != null) {
            if (code(before, 0, before.instructions.size()).equals(code(after, 0, after.instructions.size()))) {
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
            if (!code(before, 0, end).equals(code(after, 0, start))) {
                // shortcut: what the mixins append is dropped along with what they changed; tell the two apart once
                // a mod needs both
                skipped.add("a change to the static initializer of " + baseline.name.replace('/', '.')
                        + ", which has already run");
                return;
            }
        }
        MethodNode appended = new MethodNode(Opcodes.ACC_PUBLIC | Opcodes.ACC_STATIC, "initialize", "()V", null, null);
        appended.maxStack = after.maxStack;
        appended.maxLocals = after.maxLocals;
        copy(after, start, appended, baseline.name.replace('/', '.'));
        appended.instructions.insert(replays);
        for (AbstractInsnNode instruction : appended.instructions) {
            // Only the class's own static initializer may set its final fields, and compiled code may have their
            // values built in.
            if (instruction instanceof FieldInsnNode put
                    && put.getOpcode() == Opcodes.PUTSTATIC
                    && put.owner.equals(baseline.name)
                    && baseline.fields.stream().anyMatch(
                            field -> field.name.equals(put.name) && (field.access & Opcodes.ACC_FINAL) != 0)) {
                throw new UnsupportedOperationException("code a mixin appends to the static initializer of "
                        + baseline.name.replace('/', '.') + " sets its final field " + put.name);
            }
        }
        // The frames Mixin computed carry the local variables of the part that stays behind.
        appended = recompute(appended);
        appended.name = "initialize$" + Integer.toHexString(code(appended, 0, appended.instructions.size()).hashCode());
        companion.methods.add(appended);
        initializer = appended.name;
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
                    "value$" + field.name + "$" + companion.methods.size(), bridge.getDesc(), null, null);
            if (isDirect) {
                value.instructions.add(new FieldInsnNode(Opcodes.GETSTATIC, field.owner, field.name, field.desc));
                box(Type.getType(field.desc), value.instructions);
            } else {
                companion.fields.add(new FieldNode(Opcodes.ACC_PUBLIC | Opcodes.ACC_STATIC, "held$" + field.name,
                        made.getDescriptor(), null, null));
                value.instructions.add(
                        new FieldInsnNode(Opcodes.GETSTATIC, companion.name, "held$" + field.name, made.getDescriptor()));
            }
            value.instructions.add(new InsnNode(Opcodes.ARETURN));
            value = recompute(value);
            companion.methods.add(value);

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
            arguments[1] = new Handle(Opcodes.H_INVOKESTATIC, companion.name, value.name, value.desc, false);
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

    /** Copies the instructions from this index on, with the try blocks that lie within them. */
    private static void copy(MethodNode from, int start, MethodNode to, String where) {
        Map<LabelNode, LabelNode> labels = new HashMap<>();
        AbstractInsnNode[] instructions = from.instructions.toArray();
        for (int i = start; i < instructions.length; i++) {
            if (instructions[i] instanceof LabelNode label) {
                labels.put(label, new LabelNode());
            }
        }
        for (int i = start; i < instructions.length; i++) {
            List<LabelNode> named = switch (instructions[i]) {
                case JumpInsnNode jump -> List.of(jump.label);
                case TableSwitchInsnNode table -> Stream.concat(Stream.of(table.dflt), table.labels.stream()).toList();
                case LookupSwitchInsnNode lookup ->
                        Stream.concat(Stream.of(lookup.dflt), lookup.labels.stream()).toList();
                case LineNumberNode line -> List.of(line.start);
                default -> List.of();
            };
            if (labels.keySet().containsAll(named)) {
                to.instructions.add(instructions[i].clone(labels));
            } else if (!(instructions[i] instanceof LineNumberNode)) {
                throw new UnsupportedOperationException(
                        "code a mixin adds to " + where + " jumps into code that has already run");
            }
        }
        for (TryCatchBlockNode block : from.tryCatchBlocks) {
            boolean isBefore = !labels.containsKey(block.start);
            if (isBefore != !labels.containsKey(block.end) || isBefore != !labels.containsKey(block.handler)) {
                throw new UnsupportedOperationException(
                        "a try block in " + where + " spans code a mixin adds and code that has already run");
            }
            if (!isBefore) {
                to.tryCatchBlocks.add(new TryCatchBlockNode(
                        labels.get(block.start), labels.get(block.end), labels.get(block.handler), block.type));
            }
        }
    }

    /** The method with stack map frames computed for it alone. */
    private MethodNode recompute(MethodNode method) {
        ClassNode holder = new ClassNode();
        holder.version = companion.version;
        holder.access = Opcodes.ACC_PUBLIC;
        holder.name = companion.name;
        holder.superName = "java/lang/Object";
        holder.methods.add(method);
        ClassWriter writer = new ClassWriter(ClassWriter.COMPUTE_FRAMES) {
            @Override
            protected String getCommonSuperClass(String first, String second) {
                // The default loads both classes; class files answer the same without that.
                for (String ancestor = first; ancestor != null; ancestor = superName(ancestor)) {
                    if (classes.isSubclass(second, ancestor)) {
                        return ancestor;
                    }
                }
                return "java/lang/Object";
            }

            private @Nullable String superName(String name) {
                ClassNode node = classes.get(name);
                return node == null || (node.access & Opcodes.ACC_INTERFACE) != 0 ? null : node.superName;
            }
        };
        holder.accept(writer);
        ClassNode computed = new ClassNode();
        new ClassReader(writer.toByteArray()).accept(computed, ClassReader.EXPAND_FRAMES);
        return computed.methods.getFirst();
    }

    /**
     * The instructions from {@code start} to {@code end} with labels as positions and without frames, so
     * that code Mixin wrote out again unchanged compares equal.
     */
    private static List<Object> code(MethodNode method, int start, int end) {
        Map<LabelNode, Integer> positions = new HashMap<>();
        int position = 0;
        for (AbstractInsnNode instruction : method.instructions) {
            if (instruction instanceof LabelNode label) {
                positions.put(label, position);
            } else if (instruction.getOpcode() >= 0) {
                position++;
            }
        }
        List<Object> code = new ArrayList<>();
        for (int i = start; i < end; i++) {
            AbstractInsnNode instruction = method.instructions.get(i);
            if (instruction.getOpcode() < 0) {
                continue;
            }
            code.add(instruction.getOpcode());
            switch (instruction) {
                case VarInsnNode variable -> code.add(variable.var);
                case IntInsnNode constant -> code.add(constant.operand);
                case TypeInsnNode type -> code.add(type.desc);
                case FieldInsnNode field -> code.add(field.owner + '.' + field.name + ':' + field.desc);
                case MethodInsnNode call -> code.add(call.owner + '.' + call.name + call.desc);
                case InvokeDynamicInsnNode dynamic ->
                        code.add(List.of(dynamic.name, dynamic.desc, dynamic.bsm, List.of(dynamic.bsmArgs)));
                case JumpInsnNode jump -> code.add(positions.get(jump.label));
                case LdcInsnNode constant -> code.add(constant.cst);
                case IincInsnNode increment -> code.add(List.of(increment.var, increment.incr));
                case TableSwitchInsnNode table -> code.add(List.of(table.min, positions.get(table.dflt),
                        table.labels.stream().map(positions::get).toList()));
                case LookupSwitchInsnNode lookup -> code.add(List.of(lookup.keys, positions.get(lookup.dflt),
                        lookup.labels.stream().map(positions::get).toList()));
                case MultiANewArrayInsnNode array -> code.add(List.of(array.desc, array.dims));
                default -> {
                }
            }
        }
        if (start == 0 && end == method.instructions.size()) {
            for (TryCatchBlockNode block : method.tryCatchBlocks) {
                code.add(List.of(positions.get(block.start), positions.get(block.end),
                        positions.get(block.handler), String.valueOf(block.type)));
            }
        }
        return code;
    }
}

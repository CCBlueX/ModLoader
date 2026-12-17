package net.ccbluex.modloader.mixin.compiler;

import com.llamalad7.mixinextras.injector.ModifyExpressionValue;
import com.llamalad7.mixinextras.injector.ModifyReceiver;
import com.llamalad7.mixinextras.injector.v2.WrapWithCondition;
import com.llamalad7.mixinextras.injector.wrapoperation.WrapOperation;
import java.io.IOException;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Comparator;
import java.util.HashSet;
import java.util.List;
import java.util.Objects;
import java.util.Set;
import java.util.stream.Collectors;
import net.ccbluex.modloader.Framework;
import org.jspecify.annotations.Nullable;
import org.objectweb.asm.ClassReader;
import org.objectweb.asm.Opcodes;
import org.objectweb.asm.Type;
import org.objectweb.asm.tree.AbstractInsnNode;
import org.objectweb.asm.tree.AnnotationNode;
import org.objectweb.asm.tree.ClassNode;
import org.objectweb.asm.tree.FieldInsnNode;
import org.objectweb.asm.tree.MethodInsnNode;
import org.objectweb.asm.tree.MethodNode;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.extensibility.IMixinInfo;
import org.spongepowered.asm.mixin.gen.Accessor;
import org.spongepowered.asm.mixin.gen.Invoker;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.ModifyArg;
import org.spongepowered.asm.mixin.injection.ModifyArgs;
import org.spongepowered.asm.mixin.injection.Redirect;
import org.spongepowered.asm.mixin.injection.struct.InjectionInfo;
import org.spongepowered.asm.mixin.injection.throwables.InvalidInjectionException;
import org.spongepowered.asm.util.Annotations;
import org.spongepowered.asm.util.asm.MethodNodeEx;

/**
 * Rewrites mixin annotations for mods running outside the framework that started the game: makes injectors
 * optional, drops accessors whose methods already exist, follows framework replacements, wrapped methods,
 * replaced calls, and cancelling handlers, and drops handlers that fail to fit a target.
 *
 * @agent claude-fable-5-2
 * @agent claude-opus-5-5
 */
final class RelaxedMixins {

    /**
     * A call an injector point names in a method, made there or by a handler that took its place.
     *
     * @agent claude-opus-5-5
     */
    private record Occurrence(int position, @Nullable ReplacedCall replaced) {
    }

    private RelaxedMixins() {
    }

    /**
     * Takes the handler that failed out of a relaxed mixin for good, as it does not fit a target that the game's
     * framework changed; the mixin's next application goes without it. False when the mixin is not relaxed or
     * the failure names no handler of it.
     */
    static boolean drop(String target, IMixinInfo mixin, Throwable failure) {
        if (!(failure instanceof InvalidInjectionException injection) || injection.getContext() == null
                || !(injection.getContext().getMethod() instanceof MethodNode handler)) {
            return false;
        }
        // Mixin renamed the handler of its copy of the mixin already.
        String name = MethodNodeEx.getName(handler);
        boolean isDropped = false;
        for (ClassNode node : MixinHost.relaxedClasses.getOrDefault(mixin.getClassName(), List.of())) {
            isDropped |= node.methods.removeIf(method -> method.name.equals(name) && method.desc.equals(handler.desc));
        }
        if (isDropped) {
            MixinHost.dropped.computeIfAbsent(target, _ -> new ArrayList<>())
                    .add(mixin.getClassName() + "." + name + ", which does not fit " + target);
        }
        return isDropped;
    }

    /**
     * Lets every injector of the mixin find no target: the classes of a game its framework did not start differ
     * from what it was written against. Mixin merges a handler with its annotations, so the mark finds it in the
     * mixed class. An injector the mod already made optional gets no mark.
     * <p>
     * An accessor or invoker whose method the target has already, as the game's framework added it, is dropped:
     * Mixin would replace that method, and the mod's calls reach it as it is. An injector that names what the
     * framework replaced gets what took its place.
     */
    static void relax(MixinHost host, ClassNode mixin) throws IOException {
        List<ClassNode> targets = new ArrayList<>();
        // What Mixin runs over when the framework hands out no class as it was, with the game's mixins in it.
        List<ClassNode> loaded = new ArrayList<>();
        AnnotationNode mixinAnnotation = Annotations.getInvisible(mixin, Mixin.class);
        if (mixinAnnotation != null) {
            List<String> names = new ArrayList<>(Annotations.getValue(mixinAnnotation, "targets", List.<String>of()));
            Annotations.<List<Type>>getValue(mixinAnnotation, "value", List.of())
                    .forEach(type -> names.add(type.getClassName()));
            for (String name : names) {
                byte[] bytes = host.bytes(name);
                if (bytes != null) {
                    targets.add(node(bytes));
                }
                if (MixinHost.sources.apply(name) == null && MixinHost.classes.apply(name) instanceof byte[] mixed) {
                    ClassNode node = node(mixed);
                    loaded.add(node);
                    MixinHost.loadedTargets.add(name);
                    byte[] original = host.resource(name);
                    ReplacedCall.byClass.computeIfAbsent(node.name,
                            _ -> ReplacedCall.in(node, original == null ? null : node(original)));
                }
            }
        }
        Set<String> existing = new HashSet<>();
        targets.forEach(target -> target.methods.forEach(method -> existing.add(method.name + method.desc)));
        mixin.methods.removeIf(method -> existing.contains(method.name + method.desc)
                && (Annotations.getVisible(method, Accessor.class) != null
                        || Annotations.getVisible(method, Invoker.class) != null));
        Set<String> injectors = new HashSet<>();
        InjectionInfo.getRegisteredAnnotations().forEach(type -> injectors.add(Type.getDescriptor(type)));
        for (MethodNode method : mixin.methods) {
            if (method.visibleAnnotations == null) {
                continue;
            }
            for (AnnotationNode annotation : method.visibleAnnotations) {
                if (!injectors.contains(annotation.desc)) {
                    continue;
                }
                replace(annotation, targets);
                pin(annotation, method, targets);
                follow(annotation, loaded);
                retarget(annotation, loaded);
                followCancelling(annotation, loaded);
                Integer require = Annotations.getValue(annotation, "require");
                if (require == null || require != 0) {
                    Annotations.setValue(annotation, "require", 0);
                    AnnotationNode mark = new AnnotationNode(MixinHost.RELAXED);
                    mark.visit("value", method.name);
                    if (method.invisibleAnnotations == null) {
                        method.invisibleAnnotations = new ArrayList<>();
                    }
                    method.invisibleAnnotations.add(mark);
                }
            }
        }
    }

    private static ClassNode node(byte[] bytes) {
        ClassNode node = new ClassNode();
        new ClassReader(bytes).accept(node, 0);
        return node;
    }

    /**
     * Points the injector at what the game's framework put in place of a method or call it names, see
     * {@link MixinHost#replacements}.
     */
    private static void replace(AnnotationNode injector, List<ClassNode> targets) {
        List<String> selectors = new ArrayList<>(Annotations.getValue(injector, "method", List.<String>of()));
        for (Framework.Replacement replacement : MixinHost.replacements) {
            for (ClassNode target : targets) {
                if (!target.name.equals(replacement.owner())) {
                    continue;
                }
                String in = replacement.in();
                if (in == null && target.methods.stream().anyMatch(method -> method.name.equals(replacement.by()))) {
                    selectors.replaceAll(selector -> name(selector).equals(replacement.replaced())
                            ? rename(selector, replacement.by()) : selector);
                } else if (in != null && selectors.stream().anyMatch(selector -> name(selector).equals(in))
                        && !calls(target, in, replacement.replaced())) {
                    for (AnnotationNode point : points(injector)) {
                        if (replacement.replaced().equals(Annotations.getValue(point, "target"))) {
                            Annotations.setValue(point, "target", replacement.by());
                        }
                    }
                }
            }
        }
        if (!selectors.isEmpty()) {
            Annotations.setValue(injector, "method", selectors);
        }
    }

    private static void pin(AnnotationNode injector, MethodNode handler, List<ClassNode> targets) {
        String arguments = injector.desc.equals(Type.getDescriptor(Inject.class)) ? arguments(handler) : null;
        List<String> points = points(injector).stream()
                .map(point -> Annotations.<String>getValue(point, "target")).filter(Objects::nonNull).toList();
        List<String> selectors = Annotations.getValue(injector, "method", List.<String>of());
        List<String> pinned = new ArrayList<>();
        for (String selector : selectors) {
            List<MethodNode> named = selector.contains("(") || selector.contains("*") || selector.contains(":")
                    ? List.of()
                    : targets.stream().flatMap(target -> target.methods.stream())
                            .filter(method -> method.name.equals(name(selector))).toList();
            List<MethodNode> fitting = named.stream()
                    .filter(method -> arguments == null || method.desc.startsWith(arguments))
                    .filter(method -> points.isEmpty() || points.stream().anyMatch(point -> has(method, point)))
                    .toList();
            if (named.size() > 1 && !fitting.isEmpty() && fitting.size() < named.size()) {
                fitting.forEach(method -> pinned.add(selector + method.desc));
            } else {
                pinned.add(selector);
            }
        }
        if (!pinned.equals(selectors)) {
            Annotations.setValue(injector, "method", pinned);
        }
    }

    /**
     * Adds the method a game's {@code @WrapMethod} moved the named one's body into, {@code name$mixinextras$wrapped$N},
     * when the named method has none of the injector's points: that is the method as it was. A call a game's
     * {@code @WrapOperation} replaced is gone from the class, into a static bridge an instance handler cannot reach.
     */
    private static void follow(AnnotationNode injector, List<ClassNode> targets) {
        List<String> points = points(injector).stream()
                .map(point -> Annotations.<String>getValue(point, "target")).filter(Objects::nonNull).toList();
        if (points.isEmpty()) {
            return;
        }
        List<String> selectors = new ArrayList<>(Annotations.getValue(injector, "method", List.<String>of()));
        List<String> followed = new ArrayList<>(selectors);
        for (String selector : selectors) {
            for (ClassNode target : targets) {
                List<MethodNode> named = target.methods.stream()
                        .filter(method -> method.name.equals(name(selector))).toList();
                if (named.isEmpty() || named.stream().anyMatch(method -> hasAny(method, points))) {
                    continue;
                }
                for (MethodNode method : target.methods) {
                    if (method.name.startsWith(name(selector) + "$mixinextras$wrapped$") && hasAny(method, points)) {
                        followed.add(method.name + method.desc);
                    }
                }
            }
        }
        if (followed.size() > selectors.size()) {
            Annotations.setValue(injector, "method", followed);
        }
    }

    /**
     * Adds the handlers of a game's cancelling {@code @Inject} that the named method calls and that make the injector's
     * calls themselves: such a handler does the method's work in its own way and skips the rest of it. Only for
     * injectors at a value, all of the calls, which fit a handler as they fit the method.
     */
    private static void followCancelling(AnnotationNode injector, List<ClassNode> targets) {
        if (!Set.of(ModifyExpressionValue.class, WrapOperation.class, WrapWithCondition.class, ModifyReceiver.class)
                .stream().map(Type::getDescriptor).toList().contains(injector.desc)) {
            return;
        }
        List<AnnotationNode> at = points(injector);
        if (at.stream().anyMatch(point -> Annotations.<Integer>getValue(point, "ordinal") instanceof Integer ordinal
                && ordinal >= 0)) {
            return;
        }
        List<String> points = at.stream().map(point -> Annotations.<String>getValue(point, "target"))
                .filter(Objects::nonNull).toList();
        List<String> selectors = new ArrayList<>(Annotations.getValue(injector, "method", List.<String>of()));
        List<String> added = new ArrayList<>(selectors);
        for (ClassNode target : targets) {
            for (MethodNode method : target.methods) {
                if (selectors.stream().noneMatch(selector -> selects(selector, method))) {
                    continue;
                }
                for (AbstractInsnNode instruction : method.instructions) {
                    if (instruction instanceof MethodInsnNode call && ReplacedCall.isHandler(target, call)
                            && call.desc.contains("Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfo")) {
                        target.methods.stream()
                                .filter(each -> each.name.equals(call.name) && each.desc.equals(call.desc))
                                .filter(handler -> isCancelling(handler) && hasAny(handler, points))
                                .forEach(handler -> added.add(handler.name + handler.desc));
                    }
                }
            }
        }
        if (added.size() == selectors.size()) {
            return;
        }
        Annotations.setValue(injector, "method", added.stream().distinct().map(RelaxedMixins::exactly).toList());
        List<AnnotationNode> moved = new ArrayList<>();
        for (AnnotationNode point : at) {
            String target = Annotations.getValue(point, "target");
            String value = Annotations.getValue(point, "value");
            if (target == null || !Set.of("INVOKE", "FIELD").contains(value)) {
                return;
            }
            int name = target.indexOf(';');
            int desc = value.equals("FIELD") ? target.indexOf(':') : target.indexOf('(');
            AnnotationNode copy = copy(point);
            Annotations.setValue(copy, "value", "MODLOADER:CALL");
            Annotations.setValue(copy, "args", List.of("owner=" + target.substring(1, name),
                    "name=" + target.substring(name + 1, desc),
                    "desc=" + target.substring(value.equals("FIELD") ? desc + 1 : desc)));
            remove(copy, "target");
            moved.add(copy);
        }
        Annotations.setValue(injector, "at",
                Annotations.getValue(injector, "at") instanceof List<?> ? moved : moved.getFirst());
    }

    /** A selector of exactly this method: a name Mixin gave a merged method is no member name it takes otherwise. */
    private static String exactly(String selector) {
        int start = selector.indexOf('(');
        if (start < 0 || selector.chars().allMatch(c -> Character.isJavaIdentifierPart(c) || "();/[".indexOf(c) >= 0)) {
            return selector;
        }
        return "name=/^" + literal(selector.substring(0, start)) + "$/ desc=/^" + literal(selector.substring(start))
                + "$/";
    }

    private static String literal(String text) {
        StringBuilder regex = new StringBuilder();
        text.chars().forEach(c -> {
            if (!Character.isLetterOrDigit(c)) {
                regex.append('\\');
            }
            regex.append((char) c);
        });
        return regex.toString();
    }

    private static boolean isCancelling(MethodNode handler) {
        for (AbstractInsnNode instruction : handler.instructions) {
            if (instruction instanceof MethodInsnNode call
                    && call.owner.startsWith("org/spongepowered/asm/mixin/injection/callback/CallbackInfo")
                    && (call.name.equals("cancel") || call.name.equals("setReturnValue"))) {
                return true;
            }
        }
        return false;
    }

    /**
     * Points the injector at the handler calls that took the place of the calls it names in the class as loaded, see
     * {@link ReplacedCall}, and counts the calls left without them. Only where one method of the target has the
     * calls, as ordinals count per method.
     */
    private static void retarget(AnnotationNode injector, List<ClassNode> targets) {
        if (injector.desc.equals(Type.getDescriptor(Redirect.class))
                || injector.desc.equals(Type.getDescriptor(ModifyArgs.class))
                || Annotations.getValue(injector, "slice") != null) {
            return;
        }
        Object at = Annotations.getValue(injector, "at");
        List<String> selectors = Annotations.getValue(injector, "method", List.<String>of());
        List<AnnotationNode> points = new ArrayList<>();
        boolean isMoved = false;
        for (AnnotationNode point : points(injector)) {
            List<AnnotationNode> moved = retarget(point, selectors, targets);
            points.addAll(moved == null ? List.of(point) : moved);
            isMoved |= moved != null;
        }
        if (!isMoved || !(at instanceof List<?>) && points.size() != 1) {
            return;
        }
        Annotations.setValue(injector, "at", at instanceof List<?> ? points : points.getFirst());
        Integer index = Annotations.getValue(injector, "index");
        if (injector.desc.equals(Type.getDescriptor(ModifyArg.class)) && index != null && index >= 0
                && isVirtualCall(points.getFirst(), targets)) {
            Annotations.setValue(injector, "index", index + 1);
        }
    }

    private static @Nullable List<AnnotationNode> retarget(AnnotationNode point, List<String> selectors,
            List<ClassNode> targets) {
        String value = Annotations.getValue(point, "value");
        String target = Annotations.getValue(point, "target");
        if (target == null || !Set.of("INVOKE", "FIELD").contains(value)) {
            return null;
        }
        Integer opcode = Annotations.getValue(point, "opcode");
        List<List<Occurrence>> found = new ArrayList<>();
        for (ClassNode owner : targets) {
            List<ReplacedCall> replaced = ReplacedCall.byClass.getOrDefault(owner.name, List.of());
            for (MethodNode method : owner.methods) {
                if (selectors.stream().noneMatch(selector -> selects(selector, method))) {
                    continue;
                }
                List<Occurrence> occurrences = new ArrayList<>();
                int position = 0;
                for (AbstractInsnNode instruction : method.instructions) {
                    position++;
                    if (has(instruction, target) && (opcode == null || opcode < 0 || instruction.getOpcode() == opcode)) {
                        occurrences.add(new Occurrence(position, null));
                    }
                }
                for (ReplacedCall call : replaced) {
                    if (call.method().equals(method.name + method.desc) && target.equals(call.target())
                            && (opcode == null || opcode < 0 || call.original().getOpcode() == opcode)) {
                        occurrences.add(new Occurrence(call.position(), call));
                    }
                }
                if (!occurrences.isEmpty()) {
                    occurrences.sort(Comparator.comparingInt(Occurrence::position));
                    found.add(occurrences);
                }
            }
        }
        if (found.size() != 1 || found.getFirst().stream().allMatch(each -> each.replaced() == null)) {
            return null;
        }
        List<Occurrence> occurrences = found.getFirst();
        Integer ordinal = Annotations.getValue(point, "ordinal");
        if (ordinal != null && ordinal >= occurrences.size()) {
            return null;
        }
        List<AnnotationNode> moved = new ArrayList<>();
        int direct = 0;
        for (int i = 0; i < occurrences.size(); i++) {
            Occurrence occurrence = occurrences.get(i);
            ReplacedCall replaced = occurrence.replaced();
            boolean isSelected = ordinal == null || ordinal < 0 || ordinal == i;
            if (replaced == null) {
                if (isSelected) {
                    AnnotationNode copy = copy(point);
                    Annotations.setValue(copy, "ordinal", direct);
                    moved.add(copy);
                }
                direct++;
            } else if (isSelected) {
                MethodInsnNode handler = replaced.handler();
                AnnotationNode copy = copy(point);
                Annotations.setValue(copy, "value", "MODLOADER:CALL");
                Annotations.setValue(copy, "args",
                        List.of("owner=" + handler.owner, "name=" + handler.name, "desc=" + handler.desc));
                Annotations.setValue(copy, "ordinal", replaced.ordinal());
                remove(copy, "target");
                remove(copy, "opcode");
                moved.add(copy);
            }
        }
        return moved;
    }

    private static boolean isVirtualCall(AnnotationNode point, List<ClassNode> targets) {
        List<String> args = Annotations.getValue(point, "args", List.<String>of());
        for (ClassNode owner : targets) {
            for (ReplacedCall call : ReplacedCall.byClass.getOrDefault(owner.name, List.of())) {
                MethodInsnNode handler = call.handler();
                if (args.contains("name=" + handler.name) && args.contains("desc=" + handler.desc)) {
                    return call.original() instanceof MethodInsnNode original
                            && original.getOpcode() != Opcodes.INVOKESTATIC;
                }
            }
        }
        return false;
    }

    private static boolean selects(String selector, MethodNode method) {
        if (selector.contains("*")) {
            return false;
        }
        int start = selector.indexOf('(');
        return name(selector).equals(method.name) && (start < 0 || selector.substring(start).equals(method.desc));
    }

    private static AnnotationNode copy(AnnotationNode annotation) {
        AnnotationNode copy = new AnnotationNode(annotation.desc);
        copy.values = annotation.values == null ? new ArrayList<>() : new ArrayList<>(annotation.values);
        return copy;
    }

    private static void remove(AnnotationNode annotation, String key) {
        for (int i = 0; annotation.values != null && i < annotation.values.size(); i += 2) {
            if (annotation.values.get(i).equals(key)) {
                annotation.values.subList(i, i + 2).clear();
                return;
            }
        }
    }

    private static boolean hasAny(MethodNode method, List<String> points) {
        return points.stream().anyMatch(point -> has(method, point));
    }

    private static @Nullable String arguments(MethodNode handler) {
        Type[] parameters = Type.getArgumentTypes(handler.desc);
        for (int i = 0; i < parameters.length; i++) {
            if (parameters[i].getDescriptor()
                    .startsWith("Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfo")) {
                return i == 0 ? null
                        : Arrays.stream(parameters, 0, i).map(Type::getDescriptor)
                                .collect(Collectors.joining("", "(", ")"));
            }
        }
        return null;
    }

    private static List<AnnotationNode> points(AnnotationNode injector) {
        Object at = Annotations.getValue(injector, "at");
        List<?> points = at instanceof List<?> list ? list : at == null ? List.of() : List.of(at);
        return points.stream().map(AnnotationNode.class::cast).toList();
    }

    /** The method name in a selector such as {@code name}, {@code name(I)V} or {@code Lowner;name(I)V}. */
    private static String name(String selector) {
        int end = selector.indexOf('(') < 0 ? selector.length() : selector.indexOf('(');
        return selector.substring(selector.lastIndexOf(';', end) + 1, end);
    }

    private static String rename(String selector, String name) {
        int end = selector.indexOf('(') < 0 ? selector.length() : selector.indexOf('(');
        return selector.substring(0, selector.lastIndexOf(';', end) + 1) + name + selector.substring(end);
    }

    /** Whether a method of the class by this name has a call of the INVOKE target. */
    private static boolean calls(ClassNode owner, String method, String target) {
        return owner.methods.stream().anyMatch(each -> each.name.equals(method) && has(each, target));
    }

    private static boolean has(MethodNode method, String target) {
        for (AbstractInsnNode instruction : method.instructions) {
            if (has(instruction, target)) {
                return true;
            }
        }
        return false;
    }

    private static boolean has(AbstractInsnNode instruction, String target) {
        return instruction instanceof MethodInsnNode call
                && target.equals("L" + call.owner + ";" + call.name + call.desc)
                || instruction instanceof FieldInsnNode field
                        && target.equals("L" + field.owner + ";" + field.name + ":" + field.desc);
    }
}

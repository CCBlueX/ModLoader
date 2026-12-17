package net.ccbluex.modloader.mixin.compiler;

import java.io.IOException;
import java.io.InputStream;
import java.net.URL;
import java.net.URLClassLoader;
import java.util.ArrayList;
import java.util.Collection;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.function.Function;
import net.ccbluex.modloader.Framework;
import org.jspecify.annotations.Nullable;
import org.objectweb.asm.ClassReader;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.launch.platform.container.ContainerHandleVirtual;
import org.spongepowered.asm.launch.platform.container.IContainerHandle;
import org.spongepowered.asm.logging.ILogger;
import org.spongepowered.asm.mixin.MixinEnvironment.CompatibilityLevel;
import org.spongepowered.asm.mixin.MixinEnvironment.Phase;
import org.spongepowered.asm.mixin.extensibility.IMixinInfo;
import org.spongepowered.asm.mixin.transformer.IMixinTransformerFactory;
import org.spongepowered.asm.service.IAdviceProvider;
import org.spongepowered.asm.service.IClassBytecodeProvider;
import org.spongepowered.asm.service.IClassProvider;
import org.spongepowered.asm.service.IClassTracker;
import org.spongepowered.asm.service.IFeatureValidator;
import org.spongepowered.asm.service.IMixinAuditTrail;
import org.spongepowered.asm.service.IMixinInternal;
import org.spongepowered.asm.service.IMixinService;
import org.spongepowered.asm.service.ITransformerProvider;
import org.spongepowered.asm.util.Constants;
import org.spongepowered.asm.util.ReEntranceLock;

/**
 * What Mixin asks for classes, resources and loggers. Mixin creates it by name, so the session hands itself in
 * through the static fields.
 *
 * @agent claude-fable-5-2
 * @agent claude-opus-5-5
 */
public final class MixinHost implements IMixinService, IClassProvider, IClassBytecodeProvider {
    @SuppressWarnings("NullAway.Init")
    static Function<String, byte @Nullable []> sources;
    @SuppressWarnings("NullAway.Init") // the session sets it before Mixin creates the host
    static Function<String, byte @Nullable []> classes;
    static boolean client;
    @SuppressWarnings("NullAway.Init") // Mixin offers it while the session starts it
    static IMixinTransformerFactory transformers;
    /** Mixin packages of the mods running outside their own framework, see {@link RelaxedMixins#relax}. */
    static final Set<String> relaxedPackages = new HashSet<>();
    /** Marks a handler {@link RelaxedMixins#relax} made optional; its value is the handler's name in the mixin. */
    static final String RELAXED = "Lnet/ccbluex/modloader/mixin/compiler/Relaxed;";
    /** The classes of {@link #relaxedPackages} as Mixin got them, by binary name; see {@link #drop}. */
    static final Map<String, List<ClassNode>> relaxedClasses = new HashMap<>();
    /** By target, what {@link #drop} took out, in words for the person loading the mod. */
    static final Map<String, List<String>> dropped = new HashMap<>();
    /** Targets of relaxed mixins that Mixin runs over as loaded, see {@link #bytes}. */
    static final Set<String> loadedTargets = new HashSet<>();
    /** What the game's frameworks replaced, which the injectors of relaxed mixins name. */
    static List<Framework.Replacement> replacements = List.of();

    private final URLClassLoader loader = (URLClassLoader) MixinHost.class.getClassLoader();
    private final ReEntranceLock lock = new ReEntranceLock(1);
    private final Map<String, ILogger> loggers = new ConcurrentHashMap<>();

    @Override
    public String getName() {
        return "ModLoader";
    }

    @Override
    public boolean isValid() {
        return true;
    }

    @Override
    public void prepare() {
    }

    @Override
    public Phase getInitialPhase() {
        return Phase.PREINIT;
    }

    @Override
    public void offer(IMixinInternal internal) {
        if (internal instanceof IMixinTransformerFactory factory) {
            transformers = factory;
        }
    }

    @Override
    public void init() {
    }

    @Override
    public void beginPhase() {
    }

    @Override
    public void checkEnv(Object bootSource) {
    }

    @Override
    public ReEntranceLock getReEntranceLock() {
        return lock;
    }

    @Override
    public IClassProvider getClassProvider() {
        return this;
    }

    @Override
    public IClassBytecodeProvider getBytecodeProvider() {
        return this;
    }

    @Override
    public @Nullable ITransformerProvider getTransformerProvider() {
        return null;
    }

    /** Without a tracker Mixin cannot find that a target "was loaded too early"; here every target already is. */
    @Override
    public @Nullable IClassTracker getClassTracker() {
        return null;
    }

    @Override
    public @Nullable IMixinAuditTrail getAuditTrail() {
        return null;
    }

    @Override
    public IFeatureValidator getFeatureValidator() {
        return IFeatureValidator.ALLOW_ALL;
    }

    @Override
    public IAdviceProvider getAdviceProvider() {
        return IAdviceProvider.GENERIC;
    }

    @Override
    public Collection<String> getPlatformAgents() {
        return List.of("org.spongepowered.asm.launch.platform.MixinPlatformAgentDefault");
    }

    @Override
    public IContainerHandle getPrimaryContainer() {
        return new ContainerHandleVirtual(getName());
    }

    @Override
    public Collection<IContainerHandle> getMixinContainers() {
        return List.of();
    }

    @Override
    public @Nullable InputStream getResourceAsStream(String name) {
        // Quilt names the configs of its mods "#<mod id>:<resource>".
        return loader.getResourceAsStream(name.startsWith("#") ? name.substring(name.indexOf(':') + 1) : name);
    }

    @Override
    public String getSideName() {
        return client ? Constants.SIDE_CLIENT : Constants.SIDE_SERVER;
    }

    /** The game's classes are Java 25, so no config may ask for less than Mixin would otherwise start at. */
    @Override
    public CompatibilityLevel getMinCompatibilityLevel() {
        return CompatibilityLevel.JAVA_25;
    }

    @Override
    public CompatibilityLevel getMaxCompatibilityLevel() {
        return CompatibilityLevel.JAVA_25;
    }

    @Override
    public ILogger getLogger(String name) {
        return loggers.computeIfAbsent(name, StderrLogger::new);
    }

    @Override
    public URL[] getClassPath() {
        return new URL[0];
    }

    @Override
    public Class<?> findClass(String name) throws ClassNotFoundException {
        return loader.loadClass(name);
    }

    @Override
    public Class<?> findClass(String name, boolean initialize) throws ClassNotFoundException {
        return Class.forName(name, initialize, loader);
    }

    @Override
    public Class<?> findAgentClass(String name, boolean initialize) throws ClassNotFoundException {
        return Class.forName(name, initialize, loader);
    }

    @Override
    public ClassNode getClassNode(String name) throws ClassNotFoundException, IOException {
        return getClassNode(name, true, 0);
    }

    @Override
    public ClassNode getClassNode(String name, boolean runTransformers) throws ClassNotFoundException, IOException {
        return getClassNode(name, runTransformers, 0);
    }

    @Override
    public ClassNode getClassNode(String name, boolean runTransformers, int readerFlags)
            throws ClassNotFoundException, IOException {
        byte[] bytes = bytes(name);
        if (bytes == null) {
            throw new ClassNotFoundException(name);
        }
        ClassNode node = new ClassNode();
        new ClassReader(bytes).accept(node, readerFlags);
        String binaryName = node.name.replace('/', '.');
        if (relaxedPackages.stream().anyMatch(binaryName::startsWith)) {
            RelaxedMixins.relax(this, node);
            relaxedClasses.computeIfAbsent(binaryName, _ -> new ArrayList<>()).add(node);
        }
        return node;
    }

    byte @Nullable [] bytes(String name) throws IOException {
        String binaryName = name.replace('/', '.');
        String path = binaryName.replace('.', '/') + ".class";
        byte[] framed = loader.findResource(path) == null ? sources.apply(binaryName) : null;
        if (framed != null) {
            return framed;
        }
        // Mixin runs over the loaded class there, so its metadata has to know what the game's mixins added.
        if (loadedTargets.contains(binaryName) && classes.apply(binaryName) instanceof byte[] loaded) {
            return loaded;
        }
        try (InputStream in = loader.getResourceAsStream(path)) {
            return in != null ? in.readAllBytes() : classes.apply(binaryName);
        }
    }

    byte @Nullable [] resource(String name) throws IOException {
        try (InputStream in = loader.getResourceAsStream(name.replace('.', '/') + ".class")) {
            return in == null ? null : in.readAllBytes();
        }
    }

    static boolean drop(String target, IMixinInfo mixin, Throwable failure) {
        return RelaxedMixins.drop(target, mixin, failure);
    }
}

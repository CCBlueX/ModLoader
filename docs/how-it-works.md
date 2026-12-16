# How ModLoader works

What happens in the game when mods are loaded, which parts of a mod run in which game, and where the limits are.
How to use it is in the [README](../README.md).

## Loading mods

```mermaid
flowchart LR
    cli["launcher, or<br/>modloader load a.jar b.jar"] -- native library --> agent
    subgraph game ["running Minecraft"]
        agent --> loader
        loader -- "is the id loaded?" --> framework["Fabric, Quilt, NeoForge, Forge<br/>or none"]
        loader -- "own class loader" --> mod["a.jar, b.jar"]
        framework -- entrypoints --> mod
        loader -- "mixin configs" --> mixin["own Mixin"]
        mixin -- "redefine" --> classes["loaded game classes"]
        classes -- "moved methods" --> companions["companion classes"]
        companions --> mod
    end
```

One `load` takes one jar or many and treats them as the mods of one game start:

1. The system properties given with it are set before anything of the mods runs: what `-D` is at launch.
2. Every jar is read. A jar that is a mod of no framework refuses the whole load. A jar whose mod id the game's
   framework, an earlier `load` or an earlier jar of this load already has is not loaded, and `load` says so.
3. The mods bundled in the jars join them, unless the game already has them. Dependencies are checked across all of
   them, so the jars may depend on each other, in any order.
4. The mixins of all of them are compiled together and applied in one step on the game thread. There, in the order
   the jars were given, every mod runs its framework entrypoints, and after the last of them every mod runs its
   `RuntimeMod`: it finds the other mods of the load started.
5. A failure anywhere takes the whole load out of the game again.

Mods bundled in a jar unload together with it.

### Progress

A load can take a minute: Fabric is downloaded, mixins are compiled, the game thread has to get to it. With
`ModLoader::with_progress` the game reports each step as a line a player can read, such as `Reading 2 jars`,
`Downloading Fabric Loader 0.19.5`, `Bringing Fabric into the game`, `Compiling mixins`, `Waiting for the game` and
`Starting mymod`, and `Stopping mymod` and `Closing mymod` for an unload. The crate names a file beside the answer's
in the request, the loader appends a line per step, and the crate hands every line over on a thread of its own,
all of them before the request returns. Without it no file is named and nothing is written. A `modloader.jar` from
before this reports no steps.

### A game in a sandbox

A game under Flatpak or in a container has another process id, its own `/tmp` and other files than the launcher.
The crate reaches it through `/proc/<pid>/root`, as the JDK's own tools do, and copies the agent and every jar the
game does not have into `.modloader/attach` in the game's directory. A folder a property names is not copied:

```rust
if loader.can_see("/data/mymod") {
    // the game has this folder too
}
```

### Native loading and OS permissions

No Java agent or JVM option takes part. On Windows the crate writes the library path into the game and starts a
remote thread at `LoadLibraryW`, then another at the library's `ModLoader_Load`. On Linux x86-64 it stops a thread
with ptrace, calls `dlopen` and starts a separate pthread for the request. On macOS a Mach thread created with
`thread_create_running` starts that native thread. The agent finds the JVM with `JNI_GetCreatedJavaVMs`, attaches the
thread, and takes a JVMTI environment. HotSpot's attach listener and `-XX:+DisableAttachMechanism` are irrelevant.

This is outside the JVM attach API and the operating system can refuse it. Linux's default `ptrace_scope=1` permits a
parent to trace its child but not one sibling process to trace another. SIP and the Hardened Runtime on macOS can
refuse `task_for_pid` or unsigned executable memory. Antivirus software on Windows can flag remote-thread library
loading. ModLoader does not bypass these controls.

### A Fabric of the game's own

Some clients run Fabric through a layer of their own: the Fabric Loader API and its classes are there, but the loader
is a subclass of `FabricLoaderImpl`, its launcher is no Knot and refuses the classes as they were before its mixins.
ModLoader adds the mods to that loader's mod list, where they find their own container, and runs their entrypoints
itself. The bridge class goes into the game's class loader, which such a layer does not delegate to the bootstrap
loader.

Without those classes, a mod's mixins run over the game's classes as loaded, with the layer's mixins in them, which
do not run again. An injection into a method the layer wrapped whole follows the body into the method that now holds
it. One at a call the layer wrapped or redirected lands on the layer's handler call instead, and a wrap of the mod's
goes around the layer's as if both had run together. A value the mod changes in a method also changes where the
layer's cancelling hook does that method's work itself.

## What runs

| In the mod | Runs in a game with |
|---|---|
| Mixins, and code compiled against an access widener or transformer | any framework or none |
| `RuntimeMod` from the API | any framework or none |
| Fabric `main`, `client` and `server` entrypoints, and the others for the mods that ask for them; the mod is in Fabric Loader's mod list, and libraries of the game find its classes and services | Fabric, and any other but Quilt once ModLoader brought Fabric in |
| The same for a Fabric mod; the mod is in Quilt Loader's mod list, which the Fabric API on Quilt shows too. A `quilt.mod.json` is not read | Quilt |
| NeoForge `@Mod` classes, `@EventBusSubscriber` classes, mod bus lifecycle events | NeoForge |
| Forge `@Mod` class, `@EventBusSubscriber` classes, mod bus lifecycle events | Forge |

A mod built for a framework the game lacks runs its mixins and its `RuntimeMod`; with neither it is refused.

Fabric API refuses a key mapping once the game's options exist, which is where most Fabric mods register theirs.
A key a loaded mod registers through `KeyMappingHelper` joins the game's controls with the key `options.txt` has
for it, and leaves them again when the mod unloads.

## Fabric in a game without it

A Fabric mod that depends on Fabric Loader, Fabric API or Fabric Language Kotlin brings them into a game without
Fabric (Quilt runs Fabric mods itself). The first such `load` downloads the newest stable Fabric Loader with its
libraries from Fabric's servers, and Fabric API and Fabric Language Kotlin for the game's Minecraft version from
Modrinth, checks each against the SHA-512 its server gives, and keeps them in `.modloader/<version>/` of the game
directory, or in `<version>/` of the folder the system property `modloader.directory` names. Later loads take them
from there without asking the network; delete the directory to get newer ones. With `modloader.directory`, the
Fabric Loader ModLoader brings in keeps its config in `config/` there instead of the game's `config/`, and jars
nested in mods are copied to its `tmp/` instead of the system's temp folder.
Fabric Loader joins the game's class path and runs without Knot. Of Fabric API only the modules come in that the
mods of the load name in their `depends` or whose classes their jars name, in their code or in a string, with what
they depend on. They and Fabric Language Kotlin load before the mods like any other mod, and stay with Fabric Loader
until the game exits. What Fabric API only does at the game's start, such as registering its content or the events
of the start, does not happen.

A jar of Fabric Loader, Fabric API, one of its modules or Fabric Language Kotlin that is given to a `load` in such a
game is left out, and `load` says so: all of Fabric API would come in with it, and Fabric brings what fits the game
itself. In a game Fabric started, these jars load like any mod.

## Mixins

The JVM lets a loaded class change what its methods do and nothing else: no new method, field or interface. So
ModLoader runs a Mixin of its own over the class as the game defined it, keeps the class's shape, and moves the rest
into a class beside it: handler methods, added methods and the new bodies of changed methods. The loaded class only
calls over. Added fields live outside the object, and code that reads a non-public member through an access widener
reaches it the same way. Mixins the game's own Mixin applied to the same class, such as Fabric API's, run again
together with the mod's, as they would have at startup. Unloading the mod puts the classes back as they were.

### What a running game cannot take from a mod

1. Anything tied to the game's start: registry content such as blocks and items, and what a mod only sets up in an
   event of the start, such as its commands when the server starts.
2. Assets and data: the jar is not added to the resource packs.
3. A field a mixin adds gets its initializer on the first read on objects that existed before, when the initializer
   reads nothing but the object. The same goes for a handler injected at the end of a constructor that sets such a
   field without reading the constructor's arguments: it runs then, once, for that object, as Fabric API's
   networking does for a connection that was open before Fabric came in. Otherwise the field starts at zero or null
   there, and the values of a mod's fields go with the mod when it unloads.
4. A mixin that overrides a method its target only inherits, changes a constructor that has no `super(...)` call or
   makes an unsupported change before `super(...)` (such as control flow crossing `super(...)` or a `@WrapOperation`
   there), or appends code to a static initializer that sets a final field: the mod is refused with the reason. A change
   inside
   a static initializer that ran has nothing left to change; it is left out and `load` says so. A `@WrapOperation`
   there whose value went into a field of the class still runs, with the field's value as what the call returned, so a
   handler that changes the object it got changes the one the game holds (Fabric API's payload codecs).
5. An interface a mixin adds is seen by the code of the loaded mods, not by the game: the game's own `instanceof`
   stays false. In the same way an access widener cannot make a class extendable.
6. Some native libraries cannot be initialized a second time in the same process: Chromium Embedded Framework
   (`libcef`) starts once and breaks on unmap. A jar whose manifest has `ModLoader-Resident: true` stays once loaded,
   with its class loader and native libraries: unloading the mod it came in leaves it, a later load uses it, and it
   goes when the game exits. LiquidBounce's `jcef` is one, so its browser keeps running across reloads. A newer
   `modloader.jar` takes over the resident mods of the one before.
7. A method that is running when the mod loads, such as `Minecraft.run` with the game loop, keeps its old code
   until it returns; a mixin into it takes effect for the game's next call.

### Mods outside their framework

A mod outside the framework that started the game, such as a Fabric mod in a NeoForge game, meets classes that
framework never prepared for it. An injection into a part of the game NeoForge replaced, such as the hotbar it draws
as a layer, goes to the replacement. An injection that still finds no target or does not fit it, and a change the
list above refuses, are left out and `load` names them. Inside its own framework a mod applies in full or not at all.

## Unload

`unload` takes the mod's mixins out of the game and its widgets out of the open screen, clears JVM-wide references
(shutdown hooks, thread context class loaders, `ThreadLocal`s, `ClassValue` and Kotlin caches, and leaked JNI global
references), unloads the mod's native libraries, and closes its class loader so a rebuilt jar loads again without
restarting the game. Loaded mods that
depend on it go with it, and `unload` names them. A mod that was started through framework entrypoints and has no
`RuntimeMod` (or managing mod) stays until the game exits: what it registered there cannot be taken back.

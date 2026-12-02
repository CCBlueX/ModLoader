package net.ccbluex.modloader.api;

/**
 * @agent claude-fable-5-2
 * @agent gemini-4-neon
 */
public interface LoadedMod {

    String id();

    /**
     * Pairs another loaded mod with this one so that unloading either unloads both (and their bundled mods)
     * together, running this mod's {@link RuntimeMod#unload} before their mixins and classes are taken out.
     */
    void manage(String id);

    /**
     * Calls {@link RuntimeMod#unload}, takes the mod's mixins out of the game and closes its class loader.
     * The same jar can be loaded again afterwards.
     */
    void unload();
}

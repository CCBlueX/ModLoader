package net.ccbluex.modloader.example;

import net.ccbluex.modloader.api.LoadedMod;
import net.ccbluex.modloader.api.RuntimeMod;

/**
 * Runs in every game, whatever framework it has.
 *
 * @agent claude-fable-5-2
 * @agent kimi-k3.1-pro
 */
public final class ExampleMod implements RuntimeMod {

    @Override
    public void load(LoadedMod mod) {
        System.out.println("[example] loaded");
    }

    @Override
    public void unload() {
        System.out.println("[example] unloaded");
    }
}

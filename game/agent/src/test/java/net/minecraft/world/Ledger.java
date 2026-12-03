package net.minecraft.world;

/**
 * A static initializer that has run by the time a mod loads and made an object the game keeps elsewhere, as
 * Minecraft's payload codecs are.
 *
 * @agent claude-opus-5-5
 */
public final class Ledger {

    public static final StringBuilder ENTRIES = open("ledger");

    private Ledger() {
    }

    private static StringBuilder open(String name) {
        return new StringBuilder(name);
    }
}

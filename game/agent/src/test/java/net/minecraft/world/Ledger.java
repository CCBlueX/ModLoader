package net.minecraft.world;

/**
 * A static initializer that has run by the time a mod loads and made objects the game keeps elsewhere, as
 * Minecraft's payload codecs are: one as the field's value, one inside it.
 *
 * @agent claude-opus-5-5
 */
public final class Ledger {

    public static final StringBuilder ENTRIES = open("ledger");

    public static final Page PAGE = new Page(Page.first(), open("page"));

    private Ledger() {
    }

    private static StringBuilder open(String name) {
        return new StringBuilder(name);
    }

    /** @agent claude-opus-5-5 */
    public record Page(int number, StringBuilder text) {

        static int first() {
            return 1;
        }
    }
}

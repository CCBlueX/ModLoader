package game;

/**
 * @agent deepseek-v4.1-flash-free
 */
public class Constructed extends Base {
    private final int value;

    public Constructed(int input) {
        super(compute(input));
        this.value = input + super.base();
    }

    private static int compute(int value) {
        return value;
    }

    public int value() {
        return value;
    }
}

package game;

/** @agent qwen-4-max */
public class Stored extends Base {
    private final int value;

    public Stored(int input) {
        super(input = input + 1);
        this.value = finish(input);
    }

    private static int finish(int value) {
        return value;
    }

    public int value() {
        return value;
    }
}
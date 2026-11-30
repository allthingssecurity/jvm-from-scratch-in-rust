// The cost of an exception: the same one, thrown ten calls further down,
// so that unwinding passes ten frames with no handler.
public class ThrowDeep {
    static final Oops ONE = new Oops();

    static void f(int i, int depth) {
        if (depth > 0) {
            f(i, depth - 1);
        } else if (i >= 0) {
            throw ONE;
        }
    }

    public static void main(String[] args) {
        int caught = 0;
        for (int i = 0; i < 1_000_000; i++) {
            try {
                f(i, 10);
            } catch (Oops e) {
                caught++;
            }
        }
        Out.println(caught);
    }
}

// The cost of an exception: the same one each time, made once, so only
// the throw and the search for a handler remain.
public class ThrowSame {
    static final Oops ONE = new Oops();

    static void f(int i) {
        if (i >= 0) {
            throw ONE;
        }
    }

    public static void main(String[] args) {
        int caught = 0;
        for (int i = 0; i < 1_000_000; i++) {
            try {
                f(i);
            } catch (Oops e) {
                caught++;
            }
        }
        Out.println(caught);
    }
}

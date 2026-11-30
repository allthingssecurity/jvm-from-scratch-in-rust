// The cost of an exception: a new one per call, thrown to the caller.
public class ThrowNew {
    static void f(int i) {
        if (i >= 0) {
            throw new Oops();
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

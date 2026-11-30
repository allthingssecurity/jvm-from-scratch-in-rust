// An exception thrown three calls down and caught in main.
public class Unwind {
    static int c(int x) {
        return 10 / x;
    }

    static int b(int x) {
        return c(x) + 1;
    }

    static int a(int x) {
        return b(x) + 1;
    }

    public static void main(String[] args) {
        try {
            Out.println(a(0));
        } catch (ArithmeticException e) {
            Out.println(-1);
        }
    }
}

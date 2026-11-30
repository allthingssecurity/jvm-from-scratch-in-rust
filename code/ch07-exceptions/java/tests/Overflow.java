// A recursion with no end, not caught: StackOverflowError's trace.
public class Overflow {
    static int down(int n) {
        int m = n + 1;
        return down(m) + 1;
    }

    public static void main(String[] args) {
        Out.println(down(0));
    }
}

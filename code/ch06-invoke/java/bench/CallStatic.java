// The cost of a call: invokestatic.
public class CallStatic {
    static int inc(int x) {
        return x + 1;
    }

    public static void main(String[] args) {
        int s = 0;
        for (int i = 0; i < 20_000_000; i++) {
            s = inc(s);
        }
        Out.println(s);
    }
}

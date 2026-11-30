// The cost of a call: invokeinterface on the fifth of five interfaces,
// so a search of the itable has to pass four others first.
public class CallFifth {
    public static void main(String[] args) {
        Incr5 op = new Inc5();
        int s = 0;
        for (int i = 0; i < 20_000_000; i++) {
            s = op.inc(s);
        }
        Out.println(s);
    }
}

interface A1 {
}

interface A2 {
}

interface A3 {
}

interface A4 {
}

interface Incr5 {
    int inc(int x);
}

class Inc5 implements A1, A2, A3, A4, Incr5 {
    public int inc(int x) {
        return x + 1;
    }
}

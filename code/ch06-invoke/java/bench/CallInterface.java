// The cost of a call: invokeinterface, the class's only interface.
public class CallInterface {
    public static void main(String[] args) {
        Incr op = new Inc1();
        int s = 0;
        for (int i = 0; i < 20_000_000; i++) {
            s = op.inc(s);
        }
        Out.println(s);
    }
}

interface Incr {
    int inc(int x);
}

class Inc1 implements Incr {
    public int inc(int x) {
        return x + 1;
    }
}

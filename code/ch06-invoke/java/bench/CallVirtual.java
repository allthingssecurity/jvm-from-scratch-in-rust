// The cost of a call: invokevirtual through a vtable.
public class CallVirtual {
    public static void main(String[] args) {
        Op op = new Inc();
        int s = 0;
        for (int i = 0; i < 20_000_000; i++) {
            s = op.inc(s);
        }
        Out.println(s);
    }
}

abstract class Op {
    abstract int inc(int x);
}

class Inc extends Op {
    int inc(int x) {
        return x + 1;
    }
}

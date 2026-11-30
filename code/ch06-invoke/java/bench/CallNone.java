// The cost of a call (bench.sh): the same loop as CallStatic,
// CallVirtual, CallInterface and CallFifth, with the work done inline.
public class CallNone {
    public static void main(String[] args) {
        int s = 0;
        for (int i = 0; i < 20_000_000; i++) {
            s = s + 1;
        }
        Out.println(s);
    }
}

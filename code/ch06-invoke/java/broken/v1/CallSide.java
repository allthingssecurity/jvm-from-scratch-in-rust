// IncompatibleClassChangeError: two defaults, neither more specific.
public class CallSide {
    public static void main(String[] args) {
        Left l = new Both();
        Out.println(l.side());
    }
}

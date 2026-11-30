// The same conflict, called through the class instead of the interface.
public class CallSideV {
    public static void main(String[] args) {
        Both b = new Both();
        Out.println(b.side());
    }
}

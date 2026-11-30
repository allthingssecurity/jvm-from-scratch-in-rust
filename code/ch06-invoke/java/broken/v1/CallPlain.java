// IncompatibleClassChangeError: Plain no longer implements Counter.
public class CallPlain {
    public static void main(String[] args) {
        Counter c = new Plain();
        Out.println(c.next());
    }
}

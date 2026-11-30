// IncompatibleClassChangeError: count() became static.
public class CallCount {
    public static void main(String[] args) {
        Out.println(new Lib().count());
    }
}

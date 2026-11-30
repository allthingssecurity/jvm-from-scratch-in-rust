// IllegalAccessError: Outer no longer lists Inner as a nestmate.
public class CallInner {
    public static void main(String[] args) {
        Out.println(new Outer.Inner().reach(new Outer()));
    }
}

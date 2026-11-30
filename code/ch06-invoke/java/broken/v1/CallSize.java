// AbstractMethodError: size() became abstract in Base.
public class CallSize {
    public static void main(String[] args) {
        Base b = new Sub();
        Out.println(b.size());
    }
}

// IllegalAccessError: secret() became private.
public class CallSecret {
    public static void main(String[] args) {
        Out.println(new Lib().secret());
    }
}

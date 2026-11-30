// AbstractMethodError: Impl has no twice() once the default is gone.
public class CallTwice {
    public static void main(String[] args) {
        Counter c = new Impl();
        Out.println(c.twice());
    }
}

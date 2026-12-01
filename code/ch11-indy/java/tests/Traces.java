import java.util.function.IntUnaryOperator;

// An exception thrown inside a lambda: the stack trace leaves out the
// hidden frames between the caller and the lambda's body.
public class Traces {
    public static void main(String[] args) {
        IntUnaryOperator f = x -> 10 / x;
        System.out.println(f.applyAsInt(2));
        try {
            f.applyAsInt(0);
        } catch (ArithmeticException e) {
            e.printStackTrace();
        }
        Runnable r = () -> {
            throw new IllegalStateException("from a lambda");
        };
        r.run();
    }
}

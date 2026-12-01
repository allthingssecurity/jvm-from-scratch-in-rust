import java.util.function.IntSupplier;

// A capturing lambda: invokedynamic through LambdaMetafactory.
public class Lambda {
    public static void main(String[] args) {
        int x = args.length + 42;
        IntSupplier s = () -> x;
        System.out.println(s.getAsInt());
    }
}

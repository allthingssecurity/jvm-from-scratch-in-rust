import java.util.function.IntSupplier;

public class Lambda {
    public static void main(String[] args) {
        int x = args.length + 42;
        // invokedynamic through LambdaMetafactory
        IntSupplier s = () -> x;
        System.out.println(s.getAsInt());
    }
}

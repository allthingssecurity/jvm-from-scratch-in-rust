// javac compiles "a" + x to invokedynamic makeConcatWithConstants.
public class Concat {
    public static void main(String[] args) {
        int x = args.length + 42;
        System.out.println("a" + x);
    }
}

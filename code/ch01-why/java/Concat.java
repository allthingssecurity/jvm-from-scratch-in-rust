public class Concat {
    public static void main(String[] args) {
        int x = args.length + 42;
        // javac 9+ compiles this to invokedynamic makeConcatWithConstants
        System.out.println("a" + x);
    }
}

import java.util.Arrays;

/** Member classes and nests, as Spring's configuration parser asks. */
public class Nested {
    static class A {}
    class B {}
    interface C {}
    @SuppressWarnings("unused") private record D(int x) {}

    public static void main(String[] args) {
        Runnable local = () -> {};
        local.run();
        print("declared", Nested.class.getDeclaredClasses());
        print("of A", A.class.getDeclaredClasses());
        print("of int[]", int[].class.getDeclaredClasses());
        print("nest of B", B.class.getNestMembers());
        System.out.println("host of C: " + C.class.getNestHost().getName());
    }

    static void print(String what, Class<?>[] cs) {
        String[] names = Arrays.stream(cs).map(Class::getName)
            .sorted().toArray(String[]::new);
        System.out.println(what + ": " + String.join(" ", names));
    }
}

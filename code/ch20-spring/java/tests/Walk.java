import java.util.List;
import java.util.stream.Collectors;

/** StackWalker the ways Spring Boot and logging libraries use it. */
public class Walk {
    static final StackWalker W =
        StackWalker.getInstance(StackWalker.Option.RETAIN_CLASS_REFERENCE);

    public static void main(String[] args) {
        new Walk().outer();
    }

    void outer() {
        inner();
    }

    void inner() {
        // Spring Boot's deduceMainApplicationClass.
        Class<?> main = W.walk(s -> s.filter(f -> f.getMethodName()
            .equals("main")).findFirst().map(StackWalker.StackFrame
            ::getDeclaringClass)).orElse(null);
        System.out.println("main class: " + main.getName());
        List<String> all = W.walk(s -> s.map(f -> f.getClassName() + "."
            + f.getMethodName() + " " + f.getMethodType())
            .collect(Collectors.toList()));
        all.forEach(System.out::println);
        System.out.println("caller of whoCalls: " + whoCalls());
        // More frames than one batch: 40 nested calls.
        System.out.println("deep: " + deep(40));
    }

    static String whoCalls() {
        return W.getCallerClass().getName();
    }

    static long deep(int n) {
        return n == 0 ? W.walk(s -> s.count()) : deep(n - 1);
    }
}

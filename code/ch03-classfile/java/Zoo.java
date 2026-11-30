// A class file zoo: one of most things javac can put in a class file, for
// the parts of the format java.base does not use (type annotations,
// wide iinc, nested annotation values) and the ones it does.
import java.lang.annotation.*;
import java.util.*;
import java.util.function.*;

public class Zoo<T extends Comparable<T>> implements Iterable<T> {
    @Retention(RetentionPolicy.RUNTIME)
    @Target({ElementType.TYPE_USE, ElementType.TYPE_PARAMETER})
    @interface Nn {}

    enum Color { RED, GREEN }

    @Retention(RetentionPolicy.RUNTIME)
    @interface Info {
        String name() default "zoo";
        int[] sizes() default {1, 2};
        Color color() default Color.GREEN;
        Class<?> kind() default Object.class;
        char c() default 'z';
        byte b() default 1;
        short s() default 2;
        boolean flag() default true;
        long l() default 3L;
        float f() default 1.5f;
        double d() default 0.25;
        Deprecated nested() default @Deprecated(since = "21");
    }

    record Point(int x, @Nn List<String> names) {}

    sealed interface Shape permits Circle, Square {}
    record Circle(double r) implements Shape {}
    record Square(double side) implements Shape {}

    static final double TINY = Double.MIN_VALUE;
    static final float FTINY = Float.MIN_VALUE;
    static final char Q = '\'';
    static final String S = "tab\tquote\" nul\0 eé €";
    static final long BIG = Long.MIN_VALUE;

    private final List<@Nn T> items = new ArrayList<>();

    @Info(name = "a\"b", sizes = {}, nested = @Deprecated(forRemoval = true))
    public <X extends Throwable> void fail(Supplier<X> s) throws X {
        throw s.get();
    }

    public static int sum(int... xs) {
        int t = 0;
        for (int x : xs) {
            t += x;
        }
        t += 1000; // iinc with a constant that needs `wide`
        return t;
    }

    static String kind(Object o) {
        return switch (o) {
            case Integer i when i > 3 -> "big " + i;
            case Integer i -> "int";
            case String s -> s;
            default -> "?";
        };
    }

    static int month(String m) {
        switch (m) {
            case "jan": return 1;
            case "feb": return 2;
            default: return 0;
        }
    }

    static int dense(int k) {
        switch (k) {
            case 1: return 10;
            case 2: return 20;
            case 3: return 30;
            default: return -1;
        }
    }

    double area(Shape s) {
        return switch (s) {
            case Circle c -> Math.PI * c.r() * c.r();
            case Square q -> q.side() * q.side();
        };
    }

    void params(final @Deprecated int a, String b) {
        Runnable r = () -> System.out.println(a + b + items.size());
        r.run();
        try {
            Object o = (@Nn Object) b;
            synchronized (o) {
                items.clear();
            }
        } catch (@Nn RuntimeException e) {
            throw e;
        } finally {
            items.clear();
        }
    }

    public Iterator<T> iterator() {
        return new Iterator<T>() {
            public boolean hasNext() { return false; }
            public T next() { throw new NoSuchElementException(); }
        };
    }

    interface Mixed {
        default int one() { return 1; }
        static int two() { return 2; }
        private int three() { return 3; }
    }
}

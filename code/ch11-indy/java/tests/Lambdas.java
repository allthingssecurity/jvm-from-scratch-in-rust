import java.util.ArrayList;
import java.util.Comparator;
import java.util.List;
import java.util.function.BiFunction;
import java.util.function.Function;
import java.util.function.IntBinaryOperator;
import java.util.function.Supplier;

// Lambdas and method references of every kind javac makes, each an
// invokedynamic of LambdaMetafactory.metafactory.
public class Lambdas {
    int base = 100;

    int plus(int x) {
        return base + x;
    }

    static int twice(int x) {
        return 2 * x;
    }

    public static void main(String[] args) {
        Runnable r = () -> System.out.println("no capture");
        r.run();
        r.run();
        int k = args.length + 7;
        IntBinaryOperator add = (a, b) -> a + b + k;
        System.out.println(add.applyAsInt(1, 2));
        Function<Integer, Integer> st = Lambdas::twice;
        System.out.println(st.apply(21));
        Lambdas me = new Lambdas();
        Function<Integer, Integer> bound = me::plus;
        System.out.println(bound.apply(5));
        BiFunction<Lambdas, Integer, Integer> unbound = Lambdas::plus;
        System.out.println(unbound.apply(me, 6));
        Supplier<List<String>> ctor = ArrayList::new;
        List<String> list = ctor.get();
        list.add("pear");
        list.add("fig");
        list.add("banana");
        Function<String, Integer> len = String::length;
        list.sort(Comparator.comparing(len).thenComparing(s -> s));
        System.out.println(list);
        list.forEach(s -> System.out.println(s.toUpperCase()));
        for (int n = 0; n < 3; n++) {
            Supplier<String> same = () -> "one call site";
            System.out.println(same.get() + " " + n);
        }
    }
}

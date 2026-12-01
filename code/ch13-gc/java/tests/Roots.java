import java.util.ArrayList;
import java.util.List;
import java.util.function.IntSupplier;

// Objects held from every kind of root survive collections: a static
// field, a local, an operand stack slot, an interned string, a lambda's
// captured value, a class's mirror, and an identity hash code.
public class Roots {
    static List<int[]> statics = new ArrayList<>();

    static int garbage(int n) {
        int x = 0;
        for (int i = 0; i < n; i++) {
            int[] a = new int[16];
            a[3] = i;
            x += a[3] & 1;
        }
        return x;
    }

    static int sum(int[] a) {
        int s = 0;
        for (int v : a) {
            s += v;
        }
        return s;
    }

    public static void main(String[] args) {
        for (int i = 0; i < 100; i++) {
            statics.add(new int[] {i, i, i});
        }
        int[] local = {7, 8, 9};
        String interned = ("cor" + "tado").intern();
        int k = 42;
        IntSupplier lambda = () -> k + local.length;
        Object o = new Object();
        int hash = o.hashCode();
        Class<?> c = Roots.class;
        // The int[] made here sits on the operand stack while garbage()
        // allocates three million arrays.
        int stacked = sum(new int[] {1, 2, 3}) + garbage(3_000_000)
            + sum(new int[] {4, 5});
        int s = 0;
        for (int[] a : statics) {
            s += a[0] + a[1] + a[2];
        }
        System.out.println("statics " + s + ", local " + sum(local)
            + ", stacked " + stacked);
        System.out.println("interned " + (interned == "cortado")
            + ", lambda " + lambda.getAsInt()
            + ", hash kept " + (o.hashCode() == hash)
            + ", class " + c.getSimpleName());
    }
}

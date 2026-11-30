import java.io.IOException;
import java.io.Serializable;
import java.util.LinkedList;
import java.util.Objects;

// A program that uses real java.base classes from lib/modules, where they
// need neither natives nor String objects: Object itself, the JDK's linked
// list with its iterator, the interfaces every array implements, an
// exception class, a helper that throws.
public class Uses {
    public static void main(String[] args) {
        LinkedList<int[]> list = new LinkedList<>();
        for (int i = 1; i <= 5; i++) {
            list.add(new int[] {i * i});
        }
        list.addFirst(new int[] {0});
        int sum = 0;
        for (int[] a : list) {
            sum += a[0];
        }
        Out.println(sum);
        Out.println(list.size());
        Out.println(list.removeLast()[0]);
        Object o = new int[3];
        Out.println(o instanceof Cloneable);
        Out.println(o instanceof Serializable);
        Object p = new Object();
        Out.println(p.equals(p));
        Out.println(p.equals(o));
        try {
            fail();
        } catch (IOException e) {
            Out.println(2);
        }
        Objects.requireNonNull(null);
    }

    static void fail() throws IOException {
        throw new IOException();
    }
}

import java.lang.ref.PhantomReference;
import java.lang.ref.Reference;
import java.lang.ref.ReferenceQueue;
import java.lang.ref.SoftReference;
import java.lang.ref.WeakReference;
import java.util.ArrayList;
import java.util.List;
import java.util.TreeSet;
import java.util.WeakHashMap;

// The four things java.lang.ref promises: a weak reference is cleared and
// enqueued when its object is only weakly reachable; a phantom reference
// is enqueued, cleared, after that; a soft reference survives a
// collection while memory lasts and is cleared before an
// OutOfMemoryError; a WeakHashMap forgets a key nobody holds.
public class Refs {
    static Object keep;

    public static void main(String[] args) throws Exception {
        ReferenceQueue<Object> q = new ReferenceQueue<>();
        Object kept = new int[10];
        WeakReference<Object> alive = new WeakReference<>(kept, q);
        WeakReference<Object> weak = new WeakReference<>(new int[10], q);
        PhantomReference<Object> phantom =
            new PhantomReference<>(new int[10], q);
        SoftReference<Object> soft = new SoftReference<>(new int[10]);
        System.gc();
        // The order in which they come is the JVM's own: sort.
        TreeSet<String> got = new TreeSet<>();
        got.add(name(q.remove(5000), weak, phantom));
        got.add(name(q.remove(5000), weak, phantom));
        System.out.println("enqueued: " + got + "; nothing else: "
            + (q.poll() == null));
        System.out.println("weak cleared: " + (weak.get() == null)
            + ", phantom cleared: " + phantom.refersTo(null)
            + ", strongly held kept: " + (alive.get() == kept)
            + ", soft kept: " + (soft.get() != null));

        WeakHashMap<Object, String> map = new WeakHashMap<>();
        Object key = new Object();
        map.put(key, "held");
        map.put(new Object(), "dropped");
        for (int i = 0; i < 100 && map.size() > 1; i++) {
            System.gc();
            Thread.sleep(10);
        }
        System.out.println("WeakHashMap: " + map.size() + " entry, "
            + map.get(key));

        SoftReference<int[]> big = new SoftReference<>(new int[1 << 20]);
        List<int[]> hog = new ArrayList<>();
        try {
            while (true) {
                hog.add(new int[1 << 16]);
            }
        } catch (OutOfMemoryError e) {
            int n = hog.size();
            hog = null;
            System.out.println("soft referent cleared before "
                + "OutOfMemoryError: " + (big.get() == null) + " ("
                + (n > 0 ? "after some arrays" : "none") + ")");
        }
        keep = kept;
    }

    static String name(Reference<?> r, Reference<?> weak, Reference<?> ph) {
        return r == weak ? "weak" : r == ph ? "phantom" : String.valueOf(r);
    }
}

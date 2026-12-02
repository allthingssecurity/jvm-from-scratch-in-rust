import java.util.TreeMap;

// P50150 of chapter 19, made small. With -Xjit:opt,threshold=0,sync
// -Xgc:stress, linking the call site of Integer::sum loads classes that
// make the optimizing JIT throw code away, so the main thread, inside
// the bootstrap method, asks for the Deoptimize safepoint. If another
// thread (one of the JDK's: Reference Handler, Finalizer, Common-Cleaner)
// wanted a collection at that moment, the main thread let it run,
// although the Rust code that called the bootstrap method held the call
// site's appendix array in a variable; it then read the appendix from
// where the array had been, and invokedynamic called null ("threw
// java.lang.NullPointerException"), or a stale reference crashed the VM.
// It takes two threads at the right moment: run several copies at once
// (p50150.sh). HotSpot prints the same lines every time.
public class NestedSafepoint {
    static abstract class Base {
        int f;
        Base(int f) { this.f = f; }
        abstract int m(int x);
        int area() { return -1090364307; }
    }
    static class A extends Base {
        int h;
        A(int f) { super(f); h = f ^ 248; }
        int m(int x) { return h; }
    }
    static class B extends A {
        B(int f) { super(f + 23); }
        int m(int x) { return super.m(x) - 16; }
        int area() { return h; }
    }

    static long sL = -1L;
    static int[] sA = {4, -1215619170, 12, 16, 16};
    static Base sO = new B(13);

    static void p(String k, long v) { System.out.println(k + " " + v); }
    static void p(String k, double v) { System.out.println(k + " " + v); }
    static void p(String k, String v) { System.out.println(k + " " + v); }

    static double merge(String a0, double a1) {
        TreeMap<String, Integer> tm = new TreeMap<>();
        int a2 = sA[(a0.trim().compareTo(a0 + a0) & 0x7fffffff) % sA.length];
        tm.merge(a0, a2, Integer::sum);
        tm.merge(a0, a2, Integer::sum);
        p("merged", tm.toString() + tm.firstKey() + tm.headMap(a0).size());
        return a1;
    }

    public static void main(String[] args) {
        p("long", ((sL << -1347671340) + sL) + -5904032289964206318L);
        p("double", (double) (float) 2.0E9);
        try {
            System.out.println(merge("a,b,,c", 1e10));
        } catch (Throwable t) {
            System.out.println("threw " + t);
        }
    }
}

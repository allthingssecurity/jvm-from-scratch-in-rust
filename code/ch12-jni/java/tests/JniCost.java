// What a call into C costs, and what reading a Java array from C costs:
// a copy (GetIntArrayElements), a region copied into C's own buffer
// (GetIntArrayRegion), or the heap itself (GetPrimitiveArrayCritical).
public class JniCost {
    static {
        System.loadLibrary("cost");
    }

    static native int nop(int x);
    static native long sumElements(int[] a);
    static native long sumRegion(int[] a);
    static native long sumCritical(int[] a);

    static int javaNop(int x) {
        return x;
    }

    interface Sum {
        long run(int[] a);
    }

    static void time(String what, int n, int[] a, Sum s) {
        long check = 0;
        long t0 = System.nanoTime();
        for (int i = 0; i < n; i++) {
            check += s.run(a);
        }
        long ns = (System.nanoTime() - t0) / n;
        System.out.printf("%-34s %,10d ns per call (%d)%n", what, ns, check);
    }

    public static void main(String[] args) {
        int[] small = new int[1];
        int[] big = new int[1 << 20];
        for (int i = 0; i < big.length; i++) {
            big[i] = i & 0xff;
        }
        time("a static Java method", 200_000, small, a -> javaNop(a.length));
        time("a native method that returns", 200_000, small,
            a -> nop(a.length));
        time("GetIntArrayElements, 4 MB", 20, big, JniCost::sumElements);
        time("GetIntArrayRegion, 4 MB", 20, big, JniCost::sumRegion);
        time("GetPrimitiveArrayCritical, 4 MB", 20, big,
            JniCost::sumCritical);
    }
}

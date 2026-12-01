// The methods the optimizing JIT compiles to a few instructions:
// Math.min/max/abs for int and long, Math.abs(double), Math.sqrt,
// System.arraycopy and StringLatin1.equals (inside String.equals), with
// their edge cases: MIN_VALUE, NaN, -0.0, overlapping copies, failures.
public class Intrinsics {
    static long ints(int a, int b) {
        return (long) Math.min(a, b) * 31 + Math.max(a, b) * 7 + Math.abs(a);
    }

    static long longs(long a, long b) {
        return Math.min(a, b) * 31 + Math.max(a, b) * 7 + Math.abs(b);
    }

    static double doubles(double x) {
        return Math.abs(x) + Math.sqrt(Math.abs(x));
    }

    static int copy(int[] a, int from, int to, int n) {
        System.arraycopy(a, from, a, to, n);
        int s = 0;
        for (int i = 0; i < a.length; i++) {
            s = s * 31 + a[i];
        }
        return s;
    }

    static boolean same(String a, String b) {
        return a.equals(b);
    }

    public static void main(String[] args) {
        int[] is = {0, 1, -1, Integer.MIN_VALUE, Integer.MAX_VALUE, 42};
        long[] ls = {0, 1, -1, Long.MIN_VALUE, Long.MAX_VALUE, 1L << 40};
        double[] ds = {0.0, -0.0, 2.25, -2.25, Double.NaN,
            Double.POSITIVE_INFINITY, Double.NEGATIVE_INFINITY, -1e-300};
        long h = 0;
        for (int round = 0; round < 3000; round++) {
            for (int a : is) {
                for (int b : is) {
                    h = h * 31 + ints(a, b);
                }
            }
            for (long a : ls) {
                for (long b : ls) {
                    h = h * 31 + longs(a, b);
                }
            }
        }
        System.out.println(h);
        for (double d : ds) {
            double r = 0;
            for (int round = 0; round < 3000; round++) {
                r = doubles(d);
            }
            System.out.println(d + " -> " + r + " " + Math.sqrt(d));
        }
        int s = 0;
        for (int round = 0; round < 3000; round++) {
            int[] a = {1, 2, 3, 4, 5, 6, 7, 8};
            s += copy(a, 0, 2, 5) + copy(a, 3, 1, 4);
        }
        System.out.println(s);
        String[] words = {"cortado", "cortado", "Cortado", "cort", "",
            "中文", "中文", "café"};
        int eq = 0;
        for (int round = 0; round < 3000; round++) {
            for (String x : words) {
                for (String y : words) {
                    if (same(x, y)) {
                        eq++;
                    }
                }
            }
        }
        System.out.println(eq);
        Object[] objs = {"a", "b", 3};
        String[] strs = new String[3];
        try {
            System.arraycopy(objs, 0, strs, 0, 3);
        } catch (ArrayStoreException e) {
            System.out.println(e.getMessage() + " " + strs[0] + strs[1]);
        }
        try {
            copy(new int[4], 2, 0, 3);
        } catch (ArrayIndexOutOfBoundsException e) {
            System.out.println(e.getMessage());
        }
    }
}

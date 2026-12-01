// Loops whose null and range checks the optimizing JIT removes, and
// loops where it must not: the last one runs off the end of the array.
public class Checks {
    static int sum(int[] a) {
        int s = 0;
        for (int i = 0; i < a.length; i++) {
            s += a[i];
        }
        return s;
    }

    static long dot(int[] a, int[] b) {
        long s = 0;
        for (int i = 0; i < a.length; i++) {
            s += (long) a[i] * b[i]; // b's check stays: b may be shorter
        }
        return s;
    }

    static int backwards(int[] a) {
        int s = 0;
        for (int i = a.length - 1; i >= 0; i--) {
            s = s * 3 + a[i];
        }
        return s;
    }

    static int offByOne(int[] a) {
        int s = 0;
        for (int i = 0; i <= a.length; i++) {
            s += a[i];
        }
        return s;
    }

    // A counter that steps over Integer.MAX_VALUE wraps to a negative
    // index, and i < a.length still holds: its range check must stay.
    static int stride(int[] a) {
        int s = 0;
        for (int i = 5; i < a.length; i += 0x7ffffffe) {
            s += a[i];
        }
        return s;
    }

    static void fill(char[] c, char x) {
        for (int i = 0; i < c.length; i++) {
            c[i] = x;
        }
    }

    public static void main(String[] args) {
        int[] a = new int[100];
        int[] b = new int[100];
        for (int i = 0; i < a.length; i++) {
            a[i] = i;
            b[i] = 100 - i;
        }
        long t = 0;
        char[] c = new char[7];
        for (int round = 0; round < 20000; round++) {
            t += sum(a) + dot(a, b) + backwards(a);
            fill(c, (char) ('a' + round % 26));
            if (round % 2 == 0) {
                t += stride(new int[3]); // hot, but never a second step
            }
        }
        System.out.println(t + " " + new String(c));
        try {
            dot(a, new int[10]);
        } catch (ArrayIndexOutOfBoundsException e) {
            System.out.println(e.getMessage());
        }
        try {
            offByOne(a);
        } catch (ArrayIndexOutOfBoundsException e) {
            System.out.println(e.getMessage());
        }
        try {
            stride(a);
        } catch (ArrayIndexOutOfBoundsException e) {
            System.out.println(e.getMessage());
        }
        try {
            sum(null);
        } catch (NullPointerException e) {
            System.out.println(e.getMessage());
        }
    }
}

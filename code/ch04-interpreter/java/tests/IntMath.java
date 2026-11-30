// int and long arithmetic at the edges (JVMS 6.5). Values go through
// locals and parameters so javac cannot fold them at compile time.
public class IntMath {
    static int div(int a, int b) { return a / b; }
    static int rem(int a, int b) { return a % b; }
    static long ldiv(long a, long b) { return a / b; }
    static long lrem(long a, long b) { return a % b; }
    static int shl(int a, int n) { return a << n; }
    static int shr(int a, int n) { return a >> n; }
    static int ushr(int a, int n) { return a >>> n; }
    static long lshl(long a, int n) { return a << n; }
    static long lushr(long a, int n) { return a >>> n; }

    public static void main(String[] args) {
        int max = Integer.MAX_VALUE, min = Integer.MIN_VALUE;
        long lmax = Long.MAX_VALUE, lmin = Long.MIN_VALUE;
        Out.println(max + 1);            // wraps to MIN_VALUE
        Out.println(min - 1);
        Out.println(max * 2);
        Out.println(-min);               // ineg of MIN_VALUE is MIN_VALUE
        Out.println(lmax + 1);
        Out.println(div(7, 2));
        Out.println(div(-7, 2));         // rounds toward zero: -3
        Out.println(div(min, -1));       // overflows to MIN_VALUE, no trap
        Out.println(rem(-7, 2));         // sign of the dividend: -1
        Out.println(rem(7, -2));
        Out.println(rem(min, -1));       // 0
        Out.println(ldiv(lmin, -1));
        Out.println(lrem(lmin, -1));
        Out.println(shl(1, 31));
        Out.println(shl(1, 32));         // count masked to 5 bits: 1
        Out.println(shl(1, 33));
        Out.println(shl(1, -1));         // -1 & 31 = 31
        Out.println(shr(-16, 2));
        Out.println(ushr(-16, 28));
        Out.println(ushr(-1, 32));
        Out.println(lshl(1, 63));
        Out.println(lshl(1, 64));        // masked to 6 bits: 1
        Out.println(lushr(-1, 63));
        long big = 1L << 40;
        Out.println((int) big);          // l2i keeps the low 32 bits: 0
        Out.println((int) (big + 7));
        int b = 200, s = 40000, m1 = -1, a = 65;
        Out.println((byte) b);           // i2b: -56
        Out.println((short) s);          // i2s: -25536
        Out.println((int) (char) m1);    // i2c: 65535
        Out.println((char) a);
        int i = 0;
        i += 1000;                       // iinc with a wide constant
        i -= 1;
        Out.println(i);
        Out.println(lmin < lmax);        // lcmp
        Out.println(lmax + 1 == lmin);
    }
}

// float and double: NaN, signed zeros, conversions (JVMS 6.5). Values go
// through locals and parameters so javac cannot fold them.
public class FloatMath {
    static boolean lt(float a, float b) { return a < b; }   // fcmpg
    static boolean gt(float a, float b) { return a > b; }   // fcmpl
    static boolean eq(double a, double b) { return a == b; } // dcmpl
    static boolean ge(double a, double b) { return a >= b; } // dcmpl
    static int d2i(double d) { return (int) d; }
    static long d2l(double d) { return (long) d; }
    static int f2i(float f) { return (int) f; }
    static long f2l(float f) { return (long) f; }

    public static void main(String[] args) {
        float fz = 0, one = 1, f3 = 3;
        double z = 0, d1 = 1, a = 0.1, b = 0.2;
        float nan = fz / fz;
        double dnan = z / z;
        Out.println(nan);
        Out.println(lt(nan, one));       // false
        Out.println(gt(nan, one));       // false
        Out.println(lt(one, nan));
        Out.println(eq(dnan, dnan));     // NaN is not equal to itself
        Out.println(ge(dnan, z));
        Out.println(eq(z, -z));          // 0.0 == -0.0
        Out.println(-z);
        Out.println(d1 / -z);            // -Infinity
        Out.println(one / fz);
        Out.println(d2i(dnan));          // 0
        Out.println(d2i(1e10));          // saturates: 2147483647
        Out.println(d2i(-1e10));
        Out.println(d2i(-2.9));          // toward zero: -2
        Out.println(d2l(1e19));          // 9223372036854775807
        Out.println(d2l(-1e19));
        Out.println(f2i(one / fz));
        Out.println(f2l(-one / fz));
        Out.println(f2i(nan));
        Out.println(a + b);              // 0.30000000000000004
        Out.println((float) a + (float) b);
        Out.println(one / f3);
        Out.println(d1 / 3);
        double x = 5.5, two = 2;
        Out.println(x % two);            // drem: 1.5
        Out.println(-x % two);           // sign of the dividend: -1.5
        Out.println((float) x % -2f);
        Out.println((float) a);          // d2f rounds to nearest
        Out.println((double) (float) a); // 0.10000000149011612
        int big = 16777217;
        Out.println((float) big);        // i2f rounds: 1.6777216E7
        long lmax = Long.MAX_VALUE;
        Out.println((double) lmax);
        Out.println(Float.MIN_VALUE);
        Out.println(Double.MAX_VALUE * two);
        Out.println(1e7 * d1);
        Out.println(1e-3 * d1);
        Out.println(123456789 * one);
    }
}

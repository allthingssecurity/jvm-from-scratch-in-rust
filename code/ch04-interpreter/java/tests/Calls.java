// Static calls: two-slot arguments, results of every type, a method a
// subclass inherits, another class, and deep recursion.
public class Calls extends Base {
    static long mix(int a, long b, float c, double d, char e) {
        return a + b + (long) c + (long) d + e;
    }

    static double half(double d) { return d / 2; }
    static float third(float f) { return f / 3; }
    static boolean odd(long n) { return (n & 1) == 1; }
    static char next(char c) { return (char) (c + 1); }

    static int ackermann(int m, int n) {
        if (m == 0) return n + 1;
        if (n == 0) return ackermann(m - 1, 1);
        return ackermann(m - 1, ackermann(m, n - 1));
    }

    static int depth(int n) {
        return n == 0 ? 0 : 1 + depth(n - 1);
    }

    public static void main(String[] args) {
        Out.println(mix(1, 1L << 33, 2.5f, 1e3, 'A'));
        Out.println(half(7));
        Out.println(third(1));
        Out.println(odd(12345678901L));
        Out.println(next('y'));
        Out.println(Calls.twice(21));      // declared in Base
        Out.println(Helper.square(-9));
        Out.println(ackermann(2, 3));
        Out.println(depth(5000));
    }
}

class Base {
    static int twice(int x) { return 2 * x; }
}

class Helper {
    static int square(int x) { return x * x; }
}

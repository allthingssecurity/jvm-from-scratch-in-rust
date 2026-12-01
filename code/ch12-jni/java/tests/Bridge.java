// Java and C calling each other through JNI: c/bridge.c is the other
// half. The same class files and the same libbridge.so run on both JVMs.
public class Bridge {
    static {
        System.loadLibrary("bridge");
    }

    static native int add(int a, int b);
    // More arguments than registers: 9 ints and longs, 9 floats and doubles.
    static native double mix(int a, long b, float c, double d, int e, int f,
        int g, int h, double i, float j, double k, double l, double m,
        double n, double o, double p, int q);
    native String greet(String name);
    static native String[] split(String s);
    native void callback(int n);
    static native String callThrows();
    static native void fail(String msg);
    static native void keep(Object o);
    static native Object kept();
    static native int sum(int[] a);
    static native int sumCritical(int[] a);
    static native void fill(int[] a, int v);

    int counter;

    void bump(int by) {
        counter += by;
    }

    static double twice(long a, double b) {
        return 2 * (a + b);
    }

    static double mixed(long a, float b, double c, int d) {
        return a + b + c + d;
    }

    static void boom() {
        throw new UnsupportedOperationException("from Java, through C");
    }

    public static void main(String[] args) {
        System.out.println("add: " + add(40, 2));
        System.out.println("mix: " + mix(1, 2L, 3.5f, 4.25, 5, 6, 7, 8, 9.5,
            10.5f, 11, 12, 13, 14, 15, 16.125, 17));
        Bridge b = new Bridge();
        System.out.println(b.greet("Java"));
        System.out.println(b.greet("café π"));
        System.out.println(String.join("|", split("one two three")));
        b.callback(10);
        System.out.println("counter: " + b.counter);
        System.out.println(callThrows());
        try {
            fail("thrown in C");
        } catch (IllegalStateException e) {
            System.out.println("caught: " + e);
        }
        keep(new StringBuilder("held by a global reference"));
        System.gc();
        System.out.println("kept: " + kept());
        int[] a = new int[1000];
        fill(a, 3);
        System.out.println("sum: " + sum(a) + " " + sumCritical(a));
    }
}

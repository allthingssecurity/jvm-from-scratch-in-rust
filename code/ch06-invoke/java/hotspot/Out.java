// The same class for HotSpot, on top of the real System.out.
public final class Out {
    public static void println(int x) { System.out.println(x); }
    public static void println(long x) { System.out.println(x); }
    public static void println(float x) { System.out.println(x); }
    public static void println(double x) { System.out.println(x); }
    public static void println(boolean x) { System.out.println(x); }
    public static void println(char x) { System.out.println(x); }
}

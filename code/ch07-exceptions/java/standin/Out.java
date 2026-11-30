// cortado's printing stand-in until chapter 10 boots java.base: the VM
// implements these natives in Rust (vm/src/natives.rs).
public final class Out {
    public static native void println(int x);
    public static native void println(long x);
    public static native void println(float x);
    public static native void println(double x);
    public static native void println(boolean x);
    public static native void println(char x);
}

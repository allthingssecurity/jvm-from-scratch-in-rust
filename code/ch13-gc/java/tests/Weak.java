import java.lang.ref.WeakReference;

// A WeakReference does not keep its object alive: after a collection the
// referent is gone. Until chapter 14, cortado treats it as strong.
public class Weak {
    public static void main(String[] args) {
        WeakReference<Object> w = new WeakReference<>(new Object());
        System.gc();
        System.out.println("weak referent after System.gc(): "
            + (w.get() == null ? "cleared" : "still there"));
    }
}

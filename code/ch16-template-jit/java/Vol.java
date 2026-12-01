// A volatile store in a method hot enough to compile: what each JIT puts
// after the store (chapter 15: on x86-64, a StoreLoad barrier).
public class Vol {
    static volatile int v;

    static void set(int x) {
        v = x;
    }

    public static void main(String[] args) {
        for (int i = 0; i < 100_000; i++) {
            set(i);
        }
        System.out.println(v);
    }
}

// JVMS 5.5 step 7: initializing a class initializes its superclass, then
// the superinterfaces that declare default methods, then itself. An
// interface without defaults waits until one of its fields is used.
public class InitOrder {
    static int step(int n) {
        Out.println(n);
        return n;
    }

    public static void main(String[] args) {
        step(1);
        new Impl();
        step(5);
        step(Plain.X + 1);
    }
}

class Base0 {
    static {
        InitOrder.step(2);
    }
}

interface WithDefault {
    int A = InitOrder.step(3);

    default int d() {
        return A;
    }
}

interface Plain {
    int X = InitOrder.step(6);

    int m();
}

class Impl extends Base0 implements Plain, WithDefault {
    static {
        InitOrder.step(4);
    }

    public int m() {
        return 0;
    }
}

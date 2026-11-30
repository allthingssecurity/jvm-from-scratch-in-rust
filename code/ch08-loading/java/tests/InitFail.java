// JVMS 5.5 steps 5 and 11: an initializer that throws. The first use gets
// ExceptionInInitializerError, every later use NoClassDefFoundError.
public class InitFail {
    public static void main(String[] args) {
        try {
            Bad.touch();
        } catch (ExceptionInInitializerError e) {
            e.printStackTrace();
        }
        try {
            Bad.touch();
        } catch (NoClassDefFoundError e) {
            e.printStackTrace();
        }
        Out.println(Bad.ready);
    }
}

class Bad {
    static int zero = 0;
    static int ready = 1;
    static int x = 7 / zero;

    static void touch() {
    }
}

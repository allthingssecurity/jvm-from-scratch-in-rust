// JVMS 5.5 step 7: when a superclass's initializer fails, the subclass is
// erroneous too, and both throw NoClassDefFoundError afterwards.
public class InitSuper {
    public static void main(String[] args) {
        try {
            Out.println(Sub.y);
        } catch (ExceptionInInitializerError e) {
            Out.println(1);
        }
        try {
            Out.println(Sub.y);
        } catch (NoClassDefFoundError e) {
            e.printStackTrace();
        }
        try {
            Out.println(Base.x);
        } catch (NoClassDefFoundError e) {
            e.printStackTrace();
        }
    }
}

class Base {
    static int x = boom();

    static int boom() {
        throw new IllegalStateException();
    }
}

class Sub extends Base {
    static int y = 2;
}

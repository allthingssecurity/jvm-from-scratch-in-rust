// JVMS 5.5 step 11: an Error thrown by an initializer is not wrapped.
public class InitError {
    public static void main(String[] args) {
        Out.println(Deep.x);
    }
}

class Deep {
    static int x = down(0);

    static int down(int n) {
        return down(n + 1) + 1;
    }
}

// How javac compiles finally: the block is copied onto every way out of
// the try, and a catch-all handler runs it for exceptions.
public class Finally {
    static int f(int x) {
        try {
            return 10 / x;
        } catch (ArithmeticException e) {
            return -1;
        } finally {
            Out.println(x);
        }
    }

    // A return in finally replaces the exception (javac warns).
    @SuppressWarnings("finally")
    static int g() {
        try {
            throw new Problem(1);
        } finally {
            return 2;
        }
    }

    static int loop() {
        int s = 0;
        for (int i = 0; i < 5; i++) {
            try {
                if (i == 1) {
                    continue;
                }
                if (i == 3) {
                    break;
                }
                s += i;
            } finally {
                s += 10;
            }
        }
        return s;
    }

    public static void main(String[] args) {
        Out.println(f(5));
        Out.println(f(0));
        Out.println(g());
        Out.println(loop());
    }
}

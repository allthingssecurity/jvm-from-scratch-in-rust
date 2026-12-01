// Every way optimized code leaves for the interpreter, each after the
// method is hot: a failed null check, range check, zero check, cast and
// store check, a negative array size, an exception thrown by a callee
// (inlined and not) and caught by the compiled caller, a stack trace
// taken through inlined frames. The interpreter rebuilds the frames and
// throws; what is printed must be what the interpreter alone prints.
public class Deopt {
    static int length(String s) {
        return s.length(); // inlined: String.length() is small
    }

    static int get(int[] a, int i) {
        return a[i];
    }

    static int div(int a, int b) {
        return a / b;
    }

    static String cast(Object o) {
        return (String) o;
    }

    static void store(Object[] a, Object o) {
        a[0] = o;
    }

    static int[] make(int n) {
        return new int[n];
    }

    static int check(int x) {
        if (x < 0) {
            throw new IllegalArgumentException("negative: " + x);
        }
        return x * 2;
    }

    // Small: inlined into twice(), with its athrow.
    static int checked(int x) {
        if (x == 13) {
            throw new IllegalStateException();
        }
        return x;
    }

    static int twice(int x) {
        try {
            return checked(x) * 2;
        } catch (IllegalStateException e) {
            return -1;
        }
    }

    static int callsCheck(int x) {
        try {
            return check(x);
        } catch (IllegalArgumentException e) {
            return -2;
        }
    }

    static StackTraceElement[] where() {
        return new Throwable().getStackTrace();
    }

    static StackTraceElement[] inner() {
        return where(); // small: inlined
    }

    static StackTraceElement[] outer() {
        return inner(); // small: inlined
    }

    public static void main(String[] args) {
        int n = 20000;
        long sum = 0;
        int[] a = {1, 2, 3};
        Object[] strings = new String[1];
        for (int i = 0; i < n; i++) {
            sum += length("abc") + get(a, i % 3) + div(i, 7);
            sum += cast("x").length() + make(i % 4).length;
            store(strings, "s");
            sum += twice(i % 10) + callsCheck(i % 5);
        }
        System.out.println(sum);
        try {
            length(null);
        } catch (NullPointerException e) {
            System.out.println(e.getMessage());
        }
        try {
            get(a, 3);
        } catch (ArrayIndexOutOfBoundsException e) {
            System.out.println(e.getMessage());
        }
        try {
            get(null, 0);
        } catch (NullPointerException e) {
            System.out.println(e.getMessage());
        }
        try {
            div(1, 0);
        } catch (ArithmeticException e) {
            System.out.println(e.getMessage());
        }
        try {
            cast(42);
        } catch (ClassCastException e) {
            System.out.println(e.getMessage());
        }
        try {
            store(strings, 42);
        } catch (ArrayStoreException e) {
            System.out.println(e.getMessage());
        }
        try {
            make(-1);
        } catch (NegativeArraySizeException e) {
            System.out.println(e.getMessage());
        }
        System.out.println(twice(13) + " " + callsCheck(-5));
        for (int i = 0; i < n; i++) {
            if (outer().length == 0) {
                System.out.println("no frames");
            }
        }
        for (StackTraceElement e : outer()) {
            System.out.println(e);
        }
        // Thrown out of compiled code entirely.
        System.out.println(check(-7));
    }
}

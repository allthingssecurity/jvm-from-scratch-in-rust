// Catching what the VM throws and what the program throws.
public class Catch {
    static int[] numbers = new int[3];
    static int depth;

    static int divide(int a, int b) {
        return a / b;
    }

    static void down() {
        depth++;
        down();
    }

    static void inner() {
        throw new Problem(10);
    }

    static void middle() {
        inner();
    }

    // Catch, then throw again: the second handler sees the same object.
    static void rethrow() {
        try {
            middle();
        } catch (Problem p) {
            p.code++;
            throw p;
        }
    }

    // One handler for two classes (Java 7's multi-catch).
    static int multi(int which) {
        try {
            if (which == 0) {
                return divide(1, 0);
            }
            return numbers[which + 5];
        } catch (ArithmeticException | ArrayIndexOutOfBoundsException e) {
            return e instanceof ArithmeticException ? 100 : 200;
        }
    }

    public static void main(String[] args) {
        try {
            divide(1, 0);
        } catch (ArithmeticException e) {
            Out.println(1);
        }
        try {
            numbers[3] = 1;
        } catch (ArrayIndexOutOfBoundsException e) {
            Out.println(2);
        }
        try {
            numbers = new int[-1];
        } catch (NegativeArraySizeException e) {
            Out.println(3);
        }
        try {
            Object o = new Catch();
            Out.println(((Problem) o).code);
        } catch (ClassCastException e) {
            Out.println(4);
        }
        try {
            Object[] os = new Catch[1];
            os[0] = new Problem(5);
        } catch (ArrayStoreException e) {
            Out.println(5);
        }
        try {
            Problem p = null;
            Out.println(p.code);
        } catch (NullPointerException e) {
            Out.println(6);
        }
        try {
            down();
        } catch (StackOverflowError e) {
            Out.println(depth > 1000);
        }
        try {
            middle();
        } catch (RuntimeException e) {
            Out.println(((Problem) e).code);
        }
        try {
            rethrow();
        } catch (Problem p) {
            Out.println(p.code);
        }
        Out.println(multi(0) + multi(1));
        Out.println(numbers.length);
    }
}

// An exception class of the program's own, with a field.
class Problem extends RuntimeException {
    int code;

    Problem(int code) {
        this.code = code;
    }
}

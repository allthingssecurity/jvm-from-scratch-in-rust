// An exception nobody catches, with a cause: "Caused by:" and "... 1 more".
public class Uncaught {
    static void inner() {
        throw new Problem(1);
    }

    static void middle() {
        try {
            inner();
        } catch (Problem p) {
            throw new Wrapped(p);
        }
    }

    public static void main(String[] args) {
        middle();
    }
}

class Wrapped extends RuntimeException {
    Wrapped(Throwable cause) {
        super(cause);
    }
}

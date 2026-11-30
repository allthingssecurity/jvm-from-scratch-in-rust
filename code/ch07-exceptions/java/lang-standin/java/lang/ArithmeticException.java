package java.lang;

// cortado's stand-in (see Throwable.java). The VM throws it for an
// integer division by zero.
public class ArithmeticException extends RuntimeException {
    public ArithmeticException() {
    }

    public ArithmeticException(String message) {
        super(message);
    }
}

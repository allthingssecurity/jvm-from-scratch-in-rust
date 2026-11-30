package java.lang;

// cortado's stand-in (see Throwable.java). The VM throws it for a
// checkcast that fails.
public class ClassCastException extends RuntimeException {
    public ClassCastException() {
    }

    public ClassCastException(String message) {
        super(message);
    }
}

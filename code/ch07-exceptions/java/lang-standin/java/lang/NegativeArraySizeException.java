package java.lang;

// cortado's stand-in (see Throwable.java). The VM throws it for a
// negative array size.
public class NegativeArraySizeException extends RuntimeException {
    public NegativeArraySizeException() {
    }

    public NegativeArraySizeException(String message) {
        super(message);
    }
}

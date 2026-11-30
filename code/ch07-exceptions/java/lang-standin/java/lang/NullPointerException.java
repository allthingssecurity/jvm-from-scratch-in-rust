package java.lang;

// cortado's stand-in (see Throwable.java). The VM throws it for a null
// reference used as an object, with JEP 358's message.
public class NullPointerException extends RuntimeException {
    public NullPointerException() {
    }

    public NullPointerException(String message) {
        super(message);
    }
}

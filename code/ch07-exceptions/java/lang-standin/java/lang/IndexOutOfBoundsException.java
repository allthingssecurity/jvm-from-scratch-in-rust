package java.lang;

// cortado's stand-in (see Throwable.java), in the JDK's hierarchy.
public class IndexOutOfBoundsException extends RuntimeException {
    public IndexOutOfBoundsException() {
    }

    public IndexOutOfBoundsException(String message) {
        super(message);
    }
}

package java.lang;

// cortado's stand-in (see Throwable.java), in the JDK's hierarchy.
public class UnsatisfiedLinkError extends LinkageError {
    public UnsatisfiedLinkError() {
    }

    public UnsatisfiedLinkError(String message) {
        super(message);
    }
}

package java.lang;

// cortado's stand-in (see Throwable.java), in the JDK's hierarchy.
public class IncompatibleClassChangeError extends LinkageError {
    public IncompatibleClassChangeError() {
    }

    public IncompatibleClassChangeError(String message) {
        super(message);
    }
}

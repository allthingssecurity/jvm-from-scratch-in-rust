package java.lang;

// cortado's stand-in (see Throwable.java), in the JDK's hierarchy.
public class NoClassDefFoundError extends LinkageError {
    public NoClassDefFoundError() {
    }

    public NoClassDefFoundError(String message) {
        super(message);
    }
}

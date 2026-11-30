package java.lang;

// cortado's stand-in (see Throwable.java), in the JDK's hierarchy.
public class NoSuchMethodError extends IncompatibleClassChangeError {
    public NoSuchMethodError() {
    }

    public NoSuchMethodError(String message) {
        super(message);
    }
}

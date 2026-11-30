package java.lang;

// cortado's stand-in (see Throwable.java), in the JDK's hierarchy.
public class IllegalAccessError extends IncompatibleClassChangeError {
    public IllegalAccessError() {
    }

    public IllegalAccessError(String message) {
        super(message);
    }
}

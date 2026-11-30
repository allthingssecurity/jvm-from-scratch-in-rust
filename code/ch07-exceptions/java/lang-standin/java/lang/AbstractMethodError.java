package java.lang;

// cortado's stand-in (see Throwable.java), in the JDK's hierarchy.
public class AbstractMethodError extends IncompatibleClassChangeError {
    public AbstractMethodError() {
    }

    public AbstractMethodError(String message) {
        super(message);
    }
}

package java.lang;

// cortado's stand-in (see Throwable.java), in the JDK's hierarchy.
public class InstantiationError extends IncompatibleClassChangeError {
    public InstantiationError() {
    }

    public InstantiationError(String message) {
        super(message);
    }
}

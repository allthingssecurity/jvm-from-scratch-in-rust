package java.lang;

// cortado's stand-in (see Throwable.java), in the JDK's hierarchy.
public class NoSuchFieldError extends IncompatibleClassChangeError {
    public NoSuchFieldError() {
    }

    public NoSuchFieldError(String message) {
        super(message);
    }
}

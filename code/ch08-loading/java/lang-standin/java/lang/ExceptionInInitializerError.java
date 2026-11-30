package java.lang;

// cortado's stand-in (see chapter 7's Throwable.java), in the JDK's
// hierarchy: what JVMS 5.5 throws when an initializer throws an exception
// that is not an Error. The VM makes it and sets its cause directly.
public class ExceptionInInitializerError extends LinkageError {
    public ExceptionInInitializerError() {
    }

    public ExceptionInInitializerError(Throwable thrown) {
        initCause(thrown);
    }

    public Throwable getException() {
        return getCause();
    }
}

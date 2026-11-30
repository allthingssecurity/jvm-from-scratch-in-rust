package java.lang;

// cortado's stand-in (see Throwable.java), in the JDK's hierarchy.
public class VerifyError extends LinkageError {
    public VerifyError() {
    }

    public VerifyError(String message) {
        super(message);
    }
}

package java.lang;

// cortado's stand-in (see Throwable.java), in the JDK's hierarchy.
public class ClassFormatError extends LinkageError {
    public ClassFormatError() {
    }

    public ClassFormatError(String message) {
        super(message);
    }
}

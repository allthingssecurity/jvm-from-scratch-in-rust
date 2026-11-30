package java.lang;

// cortado's stand-in (see Throwable.java), in the JDK's hierarchy.
public class LinkageError extends Error {
    public LinkageError() {
    }

    public LinkageError(String message) {
        super(message);
    }
}

package java.lang;

// cortado's stand-in (see Throwable.java). The VM throws it for an
// aastore of the wrong type.
public class ArrayStoreException extends RuntimeException {
    public ArrayStoreException() {
    }

    public ArrayStoreException(String message) {
        super(message);
    }
}

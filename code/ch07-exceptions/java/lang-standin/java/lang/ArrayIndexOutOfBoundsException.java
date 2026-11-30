package java.lang;

// cortado's stand-in (see Throwable.java). The VM throws it for an
// array index out of range.
public class ArrayIndexOutOfBoundsException extends IndexOutOfBoundsException {
    public ArrayIndexOutOfBoundsException() {
    }

    public ArrayIndexOutOfBoundsException(String message) {
        super(message);
    }
}

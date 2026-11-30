package java.lang;

// cortado's stand-in (see Throwable.java). The VM throws it when the
// heap is full.
public class OutOfMemoryError extends VirtualMachineError {
    public OutOfMemoryError() {
    }

    public OutOfMemoryError(String message) {
        super(message);
    }
}

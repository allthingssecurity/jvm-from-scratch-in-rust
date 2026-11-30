package java.lang;

// cortado's stand-in (see Throwable.java). The VM throws it when a
// thread runs out of stack slots.
public class StackOverflowError extends VirtualMachineError {
    public StackOverflowError() {
    }

    public StackOverflowError(String message) {
        super(message);
    }
}

package java.lang;

// cortado's stand-in (see Throwable.java), in the JDK's hierarchy.
public class VirtualMachineError extends Error {
    public VirtualMachineError() {
    }

    public VirtualMachineError(String message) {
        super(message);
    }
}

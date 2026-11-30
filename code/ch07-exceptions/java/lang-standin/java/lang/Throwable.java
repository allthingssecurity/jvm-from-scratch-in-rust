package java.lang;

/**
 * cortado's stand-in for java.lang.Throwable, until chapter 10 loads the
 * JDK's own. Same name, same subclasses, and the same private native
 * fillInStackTrace(int) as the real class, which records the stack trace
 * in `backtrace`. cortado has no String objects before chapter 10, so the
 * VM keeps the text of a message, and this object only its number.
 */
public class Throwable {
    /**
     * The VM's number for the message: 0 for none, -1 for "the cause's
     * toString()", which is the message the JDK's Throwable(cause) sets.
     */
    private transient int message;
    /** An int[] that fillInStackTrace fills, as HotSpot fills the JDK's. */
    private transient Object backtrace;
    /** As in the JDK: the cause is `this` until someone sets it. */
    private Throwable cause = this;
    private Throwable[] suppressed;

    public Throwable() {
        fillInStackTrace();
    }

    /** A message from Java code needs a String: chapter 10. */
    public Throwable(String message) {
        fillInStackTrace();
    }

    public Throwable(String message, Throwable cause) {
        fillInStackTrace();
        this.cause = cause;
    }

    public Throwable(Throwable cause) {
        fillInStackTrace();
        this.cause = cause;
        if (cause != null) {
            message = -1;
        }
    }

    public Throwable fillInStackTrace() {
        fillInStackTrace(0);
        return this;
    }

    private native Throwable fillInStackTrace(int dummy);

    public Throwable getCause() {
        return cause == this ? null : cause;
    }

    public Throwable initCause(Throwable cause) {
        this.cause = cause;
        return this;
    }

    /** try-with-resources calls this when close() throws too. */
    public final void addSuppressed(Throwable exception) {
        if (exception == null) {
            throw new NullPointerException();
        }
        int n = suppressed == null ? 0 : suppressed.length;
        Throwable[] more = new Throwable[n + 1];
        for (int i = 0; i < n; i++) {
            more[i] = suppressed[i];
        }
        more[n] = exception;
        suppressed = more;
    }

    public final Throwable[] getSuppressed() {
        return suppressed == null ? new Throwable[0] : suppressed;
    }

    /** The same text as the JDK's, written by the VM to standard error. */
    public native void printStackTrace();

    /** Strings arrive in chapter 10. */
    public native String getMessage();

    public native String toString();
}

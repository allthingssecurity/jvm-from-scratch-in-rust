package java.lang;

/** cortado's stand-in: what try-with-resources closes. */
public interface AutoCloseable {
    void close() throws Exception;
}

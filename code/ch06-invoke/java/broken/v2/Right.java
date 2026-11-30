// Version 2: a default side() of its own, unrelated to Left's.
public interface Right {
    default int side() {
        return 2;
    }
}

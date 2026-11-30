public interface Counter {
    int next();

    default int twice() {
        return 2 * next();
    }
}

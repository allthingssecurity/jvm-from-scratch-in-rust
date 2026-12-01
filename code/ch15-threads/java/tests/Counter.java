// Two threads add to one counter a million times each, with and without
// a lock. With synchronized the total is exact; without, increments get
// lost when the threads really run at the same time.
public class Counter {
    static int locked, racy;
    static final Object lock = new Object();

    public static void main(String[] args) throws Exception {
        Runnable body = () -> {
            for (int i = 0; i < 1_000_000; i++) {
                synchronized (lock) {
                    locked++;
                }
                racy++;
            }
        };
        Thread a = new Thread(body, "a");
        Thread b = new Thread(body, "b");
        a.start();
        b.start();
        a.join();
        b.join();
        System.out.println("with synchronized: " + locked);
        System.out.println("without: " + (racy == 2_000_000 ? "exact"
            : racy < 2_000_000 ? "lost some" : "too many"));
    }
}

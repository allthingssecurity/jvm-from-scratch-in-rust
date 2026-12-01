import java.util.concurrent.locks.ReentrantLock;

// What a lock costs: one thread taking a lock nobody else wants, and
// two threads taking the same lock in turn, with synchronized and with
// a ReentrantLock. Prints the time per lock and unlock, and the count,
// which must be exact.
// Usage: java Locks [iterations per thread [sync|reentrant]]
public class Locks {
    static long count;
    static final Object lock = new Object();
    static final ReentrantLock rlock = new ReentrantLock();

    static void sync(int n) {
        for (int i = 0; i < n; i++) {
            synchronized (lock) {
                count++;
            }
        }
    }

    static void reentrant(int n) {
        for (int i = 0; i < n; i++) {
            rlock.lock();
            try {
                count++;
            } finally {
                rlock.unlock();
            }
        }
    }

    static void run(String name, int threads, int n, Runnable body)
            throws Exception {
        count = 0;
        Thread[] ts = new Thread[threads];
        long t0 = System.nanoTime();
        for (int i = 0; i < threads; i++) {
            ts[i] = new Thread(body);
            ts[i].start();
        }
        for (Thread t : ts) {
            t.join();
        }
        long ns = System.nanoTime() - t0;
        System.out.printf("%-26s %3d ns per lock, count %d%n", name,
            ns / ((long) threads * n), count);
    }

    public static void main(String[] args) throws Exception {
        int n = args.length > 0 ? Integer.parseInt(args[0]) : 2_000_000;
        String only = args.length > 1 ? args[1] : "";
        if (only.isEmpty() || only.equals("sync")) {
            run("synchronized, 1 thread", 1, n, () -> sync(n));
            run("synchronized, 2 threads", 2, n, () -> sync(n));
        }
        if (only.isEmpty() || only.equals("reentrant")) {
            run("ReentrantLock, 1 thread", 1, n, () -> reentrant(n));
            run("ReentrantLock, 2 threads", 2, n, () -> reentrant(n));
        }
    }
}

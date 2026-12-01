import java.util.ArrayDeque;

// A bounded buffer with wait and notifyAll: a producer and a consumer
// hand over 100,000 numbers (or as many as the argument says) through
// four slots.
public class WaitNotify {
    static final ArrayDeque<Integer> buf = new ArrayDeque<>();

    static void put(int v) throws InterruptedException {
        synchronized (buf) {
            while (buf.size() == 4) {
                buf.wait();
            }
            buf.add(v);
            buf.notifyAll();
        }
    }

    static int take() throws InterruptedException {
        synchronized (buf) {
            while (buf.isEmpty()) {
                buf.wait();
            }
            int v = buf.poll();
            buf.notifyAll();
            return v;
        }
    }

    public static void main(String[] args) throws Exception {
        int n = args.length > 0 ? Integer.parseInt(args[0]) : 100_000;
        Thread producer = new Thread(() -> {
            try {
                for (int i = 1; i <= n; i++) {
                    put(i);
                }
            } catch (InterruptedException e) {
                throw new RuntimeException(e);
            }
        });
        producer.start();
        long sum = 0;
        for (int i = 0; i < n; i++) {
            sum += take();
        }
        producer.join();
        System.out.println("sum " + sum);
        try {
            buf.notify();
        } catch (IllegalMonitorStateException e) {
            System.out.println(e);
        }
    }
}

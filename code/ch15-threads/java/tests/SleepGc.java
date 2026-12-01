// One thread sleeps in a native method while another allocates enough
// to need many collections. A sleeping thread is safe: the collector
// moves what it refers to and does not wait for it to wake up. Its
// objects must still be there, and intact, when it does.
public class SleepGc {
    static final class Box {
        final int value;
        Box(int value) {
            this.value = value;
        }
    }

    public static void main(String[] args) throws Exception {
        Box[] mine = new Box[1000];
        for (int i = 0; i < mine.length; i++) {
            mine[i] = new Box(i);
        }
        long[] sum = new long[1];
        Thread sleeper = new Thread(() -> {
            Box kept = new Box(42);
            try {
                Thread.sleep(500);
            } catch (InterruptedException e) {
                throw new RuntimeException(e);
            }
            sum[0] = kept.value;
        }, "sleeper");
        sleeper.start();
        long t0 = System.nanoTime();
        long garbage = 0;
        while (System.nanoTime() - t0 < 300_000_000L) {
            garbage += new int[16].length;
        }
        sleeper.join();
        long check = 0;
        for (Box b : mine) {
            check += b.value;
        }
        System.out.println("sleeper's object after the collections: "
            + sum[0] + "; main's objects: " + check
            + "; main allocated while the other slept: " + (garbage > 0));
    }
}

// JVMS 5.5 with two threads: both need Slow, whose initializer takes a
// while. One runs it; the other waits until it is done, and both see the
// value it set. The initializer runs once.
public class InitRace {
    static class Slow {
        static int runs;
        static final int value;

        static {
            runs++;
            try {
                Thread.sleep(100);
            } catch (InterruptedException e) {
                throw new RuntimeException(e);
            }
            value = 42;
        }
    }

    public static void main(String[] args) throws Exception {
        int[] seen = new int[2];
        Thread t = new Thread(() -> seen[1] = Slow.value);
        t.start();
        seen[0] = Slow.value;
        t.join();
        System.out.println("values " + seen[0] + " " + seen[1]
            + ", initializer ran " + Slow.runs + " time");
    }
}

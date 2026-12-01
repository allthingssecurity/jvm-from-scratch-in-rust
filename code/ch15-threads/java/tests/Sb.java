// A jcstress-style test of store buffering (Dekker's pattern): two
// threads, each stores 1 to its own field and then reads the other's.
//   thread 1: x = 1; r1 = y;       thread 2: y = 1; r2 = x;
// If each store happened before the other thread's load, at least one of
// r1, r2 is 1. (0, 0) means a load overtook the store before it, which
// x86-64 allows for plain fields (a store waits in the store buffer) and
// the Java memory model forbids for volatile ones.
// Usage: java Sb plain|volatile [rounds]
public class Sb {
    static final int BATCH = 1024;

    static final class Plain {
        int x, y;
    }

    static final class Vol {
        volatile int x, y;
    }

    // A two-thread spin barrier: each side counts the barriers it
    // reached and waits for the other's count to catch up.
    static volatile int arrive1, arrive2;

    static void await1(int phase) {
        arrive1 = phase;
        while (arrive2 < phase) {
            Thread.onSpinWait();
        }
    }

    static void await2(int phase) {
        arrive2 = phase;
        while (arrive1 < phase) {
            Thread.onSpinWait();
        }
    }

    public static void main(String[] args) throws Exception {
        boolean vol = args.length > 0 && args[0].equals("volatile");
        int rounds = args.length > 1 ? Integer.parseInt(args[1]) : 2000;
        Plain[] ps = new Plain[BATCH];
        Vol[] vs = new Vol[BATCH];
        int[] r1 = new int[BATCH];
        int[] r2 = new int[BATCH];
        long[] outcomes = new long[4];
        Thread other = new Thread(() -> {
            for (int round = 1; round <= rounds; round++) {
                await2(2 * round - 1);
                if (vol) {
                    for (int i = 0; i < BATCH; i++) {
                        Vol s = vs[i];
                        s.y = 1;
                        r2[i] = s.x;
                    }
                } else {
                    for (int i = 0; i < BATCH; i++) {
                        Plain s = ps[i];
                        s.y = 1;
                        r2[i] = s.x;
                    }
                }
                await2(2 * round);
            }
        });
        other.start();
        for (int round = 1; round <= rounds; round++) {
            for (int i = 0; i < BATCH; i++) {
                ps[i] = new Plain();
                vs[i] = new Vol();
            }
            await1(2 * round - 1);
            if (vol) {
                for (int i = 0; i < BATCH; i++) {
                    Vol s = vs[i];
                    s.x = 1;
                    r1[i] = s.y;
                }
            } else {
                for (int i = 0; i < BATCH; i++) {
                    Plain s = ps[i];
                    s.x = 1;
                    r1[i] = s.y;
                }
            }
            await1(2 * round);
            for (int i = 0; i < BATCH; i++) {
                outcomes[r1[i] * 2 + r2[i]]++;
            }
        }
        other.join();
        System.out.printf("%s fields, %d tests: (0, 0) %d, (0, 1) %d, "
            + "(1, 0) %d, (1, 1) %d%n", vol ? "volatile" : "plain",
            (long) rounds * BATCH, outcomes[0], outcomes[1], outcomes[2],
            outcomes[3]);
    }
}

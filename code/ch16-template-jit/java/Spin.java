// A thread that spends its time in a compiled loop which allocates
// nothing and calls nothing, while main allocates: every young
// collection must first stop the spinner, and the only place it can stop
// is a safepoint poll in that loop.
public class Spin {
    static volatile boolean done;

    static long mix(long n, int k) {
        for (int i = 0; i < k; i++) {
            n = n * 31 + i;
        }
        return n;
    }

    public static void main(String[] args) throws Exception {
        long[] spun = new long[1];
        Thread spinner = new Thread(() -> {
            long n = 0;
            for (int i = 0; i < 300; i++) {
                n = mix(n, 1000); // hot: compiled after 200 calls
            }
            while (!done) {
                n = mix(n, 100_000_000);
            }
            spun[0] = n;
        });
        spinner.start();
        long sum = 0;
        for (int i = 0; i < 3_000_000; i++) {
            int[] a = new int[16];
            a[i & 15] = i;
            sum += a[i & 15];
        }
        done = true;
        spinner.join();
        System.out.println("allocated 3000000 arrays, sum " + sum
            + ", spinner stopped: " + (spun[0] != 0));
    }
}

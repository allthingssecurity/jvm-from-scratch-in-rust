// fib(30) and Loops' work, five rounds each, timed inside the program:
// the later rounds run compiled code only, without startup or compiling.
public class Rounds {
    public static void main(String[] args) {
        int[] a = new int[1024];
        for (int i = 0; i < a.length; i++) {
            a[i] = i * 7919;
        }
        for (int r = 1; r <= 5; r++) {
            long t0 = System.nanoTime();
            int f = Fib.fib(30);
            long t1 = System.nanoTime();
            long s = 0;
            for (int k = 0; k < 2000; k++) {
                s += Loops.work(a, 5000);
            }
            long t2 = System.nanoTime();
            System.out.println("round " + r + ": fib " + f + " "
                + (t1 - t0) / 100000 / 10.0 + " ms, loops " + s + " "
                + (t2 - t1) / 100000 / 10.0 + " ms");
        }
    }
}

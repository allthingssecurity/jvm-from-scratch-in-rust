// A loop benchmark: int and long arithmetic, a division, an array, a
// branch, in a method called 2000 times, so that a JIT without on-stack
// replacement compiles it early (after about 100 calls).
public class Loops {
    static long work(int[] a, int n) {
        long s = 0;
        for (int i = 0; i < n; i++) {
            int x = a[i & 1023];
            s += (x ^ i) * 31 + i % 7;
            if ((s & 1) == 0) {
                s >>= 1;
            }
        }
        return s;
    }

    public static void main(String[] args) {
        int[] a = new int[1024];
        for (int i = 0; i < a.length; i++) {
            a[i] = i * 7919;
        }
        // Loops [CALLS]: work() CALLS times (for a profile).
        int calls = args.length > 0 ? Integer.parseInt(args[0]) : 2000;
        long t = 0;
        for (int k = 0; k < calls; k++) {
            t += work(a, 5000);
        }
        System.out.println(t);
    }
}

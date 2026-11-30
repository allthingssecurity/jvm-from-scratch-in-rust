// Loop benchmark, ints and longs: the longest Collatz chain below 1,000,000.
public class Collatz {
    static int steps(long n) {
        int s = 0;
        while (n != 1) {
            n = (n & 1) == 0 ? n >> 1 : 3 * n + 1;
            s++;
        }
        return s;
    }

    public static void main(String[] args) {
        int best = 0, arg = 0;
        for (int i = 1; i < 1000000; i++) {
            int s = steps(i);
            if (s > best) {
                best = s;
                arg = i;
            }
        }
        Out.println(arg);
        Out.println(best);
    }
}

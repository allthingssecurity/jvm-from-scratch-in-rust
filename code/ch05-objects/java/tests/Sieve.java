// Array benchmark: the primes below 2,000,000, 20 times over.
public class Sieve {
    static int primes(int n) {
        boolean[] composite = new boolean[n];
        int count = 0;
        for (int i = 2; i < n; i++) {
            if (!composite[i]) {
                count++;
                for (long j = (long) i * i; j < n; j += i) {
                    composite[(int) j] = true;
                }
            }
        }
        return count;
    }

    public static void main(String[] args) {
        int count = 0;
        for (int r = 0; r < 20; r++) {
            count = primes(2_000_000);
        }
        Out.println(count);
    }
}

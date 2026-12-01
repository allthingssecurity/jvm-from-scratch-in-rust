// fib(30), chapter 4's benchmark: 2,692,537 calls, almost nothing else.
public class Fib {
    static int fib(int n) {
        if (n < 2) {
            return n;
        }
        return fib(n - 1) + fib(n - 2);
    }

    // Fib [N [TIMES]]: fib(N), TIMES times (for a profile).
    public static void main(String[] args) {
        int n = args.length > 0 ? Integer.parseInt(args[0]) : 30;
        int times = args.length > 1 ? Integer.parseInt(args[1]) : 1;
        int f = 0;
        for (int i = 0; i < times; i++) {
            f = fib(n);
        }
        System.out.println(f);
    }
}

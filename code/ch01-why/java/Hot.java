// A small hot method: the JIT compiles sum, and PrintCompilation shows it.
public class Hot {
    static int sum(int[] a) {
        int s = 0;
        for (int i = 0; i < a.length; i++) {
            s += a[i];
        }
        return s;
    }

    public static void main(String[] args) {
        int[] a = new int[1000];
        for (int i = 0; i < a.length; i++) {
            a[i] = i;
        }
        long total = 0;
        int n = args.length > 0 ? Integer.parseInt(args[0]) : 20000;
        for (int r = 0; r < n; r++) {
            total += sum(a);
        }
        System.out.println(total);
    }
}

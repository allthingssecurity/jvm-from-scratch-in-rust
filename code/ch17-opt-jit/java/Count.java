// One long loop in a method called once: only on-stack replacement can
// run it compiled. Count [N]: N iterations (50 million by default).
public class Count {
    public static void main(String[] args) {
        int n = args.length > 0 ? Integer.parseInt(args[0]) : 50_000_000;
        long s = 0;
        for (int i = 0; i < n; i++) {
            s += i % 7 == 0 ? i : 1;
        }
        System.out.println(s);
    }
}

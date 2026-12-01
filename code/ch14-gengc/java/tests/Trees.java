// A garbage collection workout in the style of Boehm's GCBench: one
// long-lived tree, and many short-lived ones built and dropped.
public class Trees {
    Trees left;
    Trees right;
    int value;

    static Trees build(int depth) {
        Trees t = new Trees();
        t.value = depth;
        if (depth > 0) {
            t.left = build(depth - 1);
            t.right = build(depth - 1);
        }
        return t;
    }

    static int check(Trees t) {
        return t.left == null ? t.value : t.value + check(t.left)
            - check(t.right);
    }

    static int count(Trees t) {
        return t == null ? 0 : 1 + count(t.left) + count(t.right);
    }

    public static void main(String[] args) {
        int rounds = args.length > 0 ? Integer.parseInt(args[0]) : 200;
        Trees kept = build(16);
        long sum = 0;
        for (int i = 0; i < rounds; i++) {
            sum += check(build(12));
        }
        System.out.println("short-lived trees: " + rounds + ", sum " + sum);
        System.out.println("long-lived tree: " + count(kept) + " nodes");
    }
}

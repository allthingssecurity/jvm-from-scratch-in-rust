// Allocation benchmark: build binary trees and count their nodes. With no
// collector, every node stays in the heap: 2^17 - 1 nodes, 20 times.
public class Trees {
    Trees left;
    Trees right;

    static Trees build(int depth) {
        Trees t = new Trees();
        if (depth > 0) {
            t.left = build(depth - 1);
            t.right = build(depth - 1);
        }
        return t;
    }

    public static void main(String[] args) {
        long total = 0;
        for (int r = 0; r < 20; r++) {
            total += size(build(16));
        }
        Out.println(total);
    }

    static int size(Trees t) {
        return t == null ? 0 : 1 + size(t.left) + size(t.right);
    }
}

// A loop with a call in it: total() calls at() for every element. The
// optimizing JIT inlines at(), so one compiled frame stands for two
// methods, and -Xtrace:ir shows the graph: blocks, phis at the loop,
// the checks that may leave, the safepoint poll.
public class Sum {
    static int at(int[] a, int i) {
        return a[i];
    }

    static int total(int[] a) {
        int s = 0;
        for (int i = 0; i < a.length; i++) {
            s += at(a, i);
        }
        return s;
    }

    public static void main(String[] args) {
        int[] a = new int[100];
        for (int i = 0; i < a.length; i++) {
            a[i] = i;
        }
        long t = 0;
        for (int round = 0; round < 20000; round++) {
            t += total(a);
        }
        System.out.println(t);
    }
}

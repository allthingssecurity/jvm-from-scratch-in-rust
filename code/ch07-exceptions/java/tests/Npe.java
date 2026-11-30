// Helpful NullPointerException messages (JEP 358): each case is caught
// and printed with printStackTrace, which prints the message.
public class Npe {
    int[] arr;
    Npe next;
    int x;
    static Npe nothing;

    static Npe make() {
        return null;
    }

    static int length(int[] a) {
        return a.length;
    }

    int viaThis() {
        return next.x;
    }

    static int local() {
        Npe n = make();
        return n.x;
    }

    static int returned() {
        return make().x;
    }

    static int field() {
        return nothing.x;
    }

    static int element(Npe[] ns, int i) {
        return ns[i].x;
    }

    static int chain() {
        Npe n = new Npe();
        n.next = new Npe();
        return n.next.next.x;
    }

    static void assign() {
        Npe n = make();
        n.x = 1;
    }

    static int load() {
        Npe n = new Npe();
        return n.arr[0];
    }

    static void store(long[] a) {
        a[1] = 2;
    }

    static void call() {
        Npe n = make();
        n.viaThis();
    }

    static void throwNull() {
        RuntimeException e = null;
        throw e;
    }

    static int deep(Npe n) {
        return n.next.next.next.next.next.next.x;
    }

    public static void main(String[] args) {
        for (int i = 0; i < 14; i++) {
            try {
                switch (i) {
                    case 0 -> length(null);
                    case 1 -> new Npe().viaThis();
                    case 2 -> local();
                    case 3 -> returned();
                    case 4 -> field();
                    case 5 -> element(new Npe[3], 2);
                    case 6 -> chain();
                    case 7 -> assign();
                    case 8 -> load();
                    case 9 -> store(null);
                    case 10 -> call();
                    case 11 -> throwNull();
                    case 12 -> deep(new Npe());
                    default -> (new Npe[1])[0].x = 3;
                }
            } catch (NullPointerException e) {
                e.printStackTrace();
            }
        }
    }
}

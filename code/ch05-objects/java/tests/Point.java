// The probe's class for object layout (results/raw/probe-layout.txt),
// with `next` typed Point instead of Object (casts are chapter 6's), a
// constructor, and a linked list of points.
public class Point {
    byte tag;
    int x;
    long id;
    Point next;
    boolean seen;

    Point() {
    }

    Point(int x, long id, Point next) {
        this.x = x;
        this.id = id;
        this.next = next;
        this.tag = (byte) x;
    }

    public static void main(String[] args) {
        Point list = null;
        for (int i = 1; i <= 1000; i++) {
            list = new Point(i, 1_000_000_000_000L + i, list);
        }
        long sum = 0;
        int n = 0;
        for (Point p = list; p != null; p = p.next) {
            sum += p.x + p.id + p.tag;
            p.seen = true;
            n++;
        }
        Out.println(n);
        Out.println(sum);
        Out.println(list.tag);           // (byte) 1000 = -24
        Out.println(list.seen);
        Out.println(new Point().next == null);
    }
}

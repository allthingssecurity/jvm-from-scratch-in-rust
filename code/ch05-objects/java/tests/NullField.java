// A field read through null.
public class NullField {
    public static void main(String[] args) {
        Point p = new Point();
        p.next = null;
        Point q = p.next;
        Out.println(q.x);
    }
}

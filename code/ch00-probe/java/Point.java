// A small class for object-layout probes (chapter 5).
public class Point {
    byte tag;
    int x;
    long id;
    Object next;
    boolean seen;

    public static void main(String[] args) {
        System.out.println(new Point().x);
    }
}

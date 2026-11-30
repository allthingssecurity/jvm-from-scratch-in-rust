// An array of an interface type that is really an Sq[].
public class ShapeStore {
    public static void main(String[] args) {
        Shape[] shapes = new Sq[2];
        shapes[0] = new Sq(2);
        Out.println(shapes[0].area());
        shapes[1] = new Tri(2);
        Out.println(shapes[1].area());
    }
}

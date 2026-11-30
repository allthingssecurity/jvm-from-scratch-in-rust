// A Shape stored into an array that is really a Point[].
public class StoreCheck {
    public static void main(String[] args) {
        Object[] points = new Point[1];
        points[0] = new Point();
        Out.println(1);
        points[0] = new Square(1, 2, 3);
        Out.println(2);
    }
}

// A record's toString, equals and hashCode are invokedynamic of
// ObjectMethods.bootstrap; a switch on types is invokedynamic of
// SwitchBootstraps.typeSwitch.
public class Records {
    record Point(int x, int y) {}

    sealed interface Shape permits Circle, Square {}
    record Circle(double r) implements Shape {}
    record Square(double side) implements Shape {}

    static String describe(Object o) {
        return switch (o) {
            case Circle c -> "circle " + c.r();
            case Square s -> "square " + s.side();
            case String s -> "string " + s;
            default -> "something else";
        };
    }

    public static void main(String[] args) {
        Point p = new Point(3, 4);
        System.out.println(p);
        System.out.println(p.equals(new Point(3, 4)) + " "
            + (p.hashCode() == new Point(3, 4).hashCode()));
        System.out.println(describe(new Circle(1.5)));
        System.out.println(describe(new Square(2)));
        System.out.println(describe("hi"));
        System.out.println(describe(42));
    }
}

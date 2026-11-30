// The objects JolLayouts measures on HotSpot, made on cortado, so that
// -Xtrace:layout prints the layout of each class once.
public class Layouts {
    public static void main(String[] args) {
        Object[] samples = {
            new Point(), new Square(1, 2, 3), new Labelled(1, 'a', 1),
            new Trees(), new int[3], new long[3], new byte[5], new Point[2],
        };
        Out.println(samples.length);
    }
}

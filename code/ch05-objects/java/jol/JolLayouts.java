// HotSpot's layout of the same classes and arrays, as JOL reports it
// (HotSpot only: JOL is a Java library that asks the running JVM).
import org.openjdk.jol.info.ClassLayout;

public class JolLayouts {
    public static void main(String[] args) {
        Object[] samples = {
            new Point(), new Square(1, 2, 3), new Labelled(1, 'a', 1),
            new Trees(), new int[3], new long[3], new byte[5], new Point[2],
        };
        for (Object o : samples) {
            System.out.println(ClassLayout.parseInstance(o).toPrintable());
        }
    }
}

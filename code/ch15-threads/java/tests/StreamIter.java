import java.util.Iterator;
import java.util.List;

/**
 * A stream read through its iterator: java.base's WrappingSpliterator
 * then binds a method reference to a SpinedBuffer (b::accept), a
 * lambda class whose constructor takes the buffer.
 */
public class StreamIter {
    public static void main(String[] args) {
        Iterator<Integer> it =
            List.of(1, 2, 3).stream().map(x -> x * 2).iterator();
        StringBuilder sb = new StringBuilder();
        while (it.hasNext()) {
            sb.append(it.next()).append(' ');
        }
        System.out.println(sb.toString().trim());
    }
}

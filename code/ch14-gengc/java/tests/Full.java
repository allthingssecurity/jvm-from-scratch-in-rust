import java.util.ArrayList;
import java.util.List;

// Live data that keeps growing: the heap expands up to -Xmx, and then
// the collector can find nothing to free.
public class Full {
    public static void main(String[] args) {
        List<long[]> live = new ArrayList<>();
        try {
            while (true) {
                live.add(new long[1024]);
            }
        } catch (OutOfMemoryError e) {
            int n = live.size();
            live = null;
            System.out.println(e + " after " + n + " arrays of 8 KB");
        }
    }
}

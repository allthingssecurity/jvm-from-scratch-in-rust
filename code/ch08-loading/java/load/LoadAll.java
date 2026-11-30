import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;

// Loads, without initializing, every class named in a file, through the
// boot loader, as cortado -Xload does: Class.forName(name, false, null).
// Prints how many and how long the loop took.
public class LoadAll {
    public static void main(String[] args) throws Exception {
        List<String> names = Files.readAllLines(Path.of(args[0]));
        long start = System.nanoTime();
        int n = 0;
        for (String name : names) {
            Class.forName(name, false, null);
            n++;
        }
        long ns = System.nanoTime() - start;
        System.out.printf("%d loaded in %.1f ms%n", n, ns / 1e6);
    }
}

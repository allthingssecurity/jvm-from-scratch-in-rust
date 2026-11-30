import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;

// Loads and links, without initializing, every class named in a file,
// through the boot loader. Class.forName(name, false, null) only loads;
// getDeclaredFields links the class first (JVM_GetClassDeclaredFields
// calls link_class), and with -XX:+BytecodeVerificationLocal linking a
// boot class verifies it. Prints how many and how long the loop took.
public class LinkAll {
    public static void main(String[] args) throws Exception {
        List<String> names = Files.readAllLines(Path.of(args[0]));
        long start = System.nanoTime();
        int n = 0, failed = 0;
        for (String name : names) {
            try {
                Class.forName(name, false, null).getDeclaredFields();
                n++;
            } catch (Throwable t) {
                failed++;
                System.out.println(name + ": " + t);
            }
        }
        long ns = System.nanoTime() - start;
        System.out.printf("%d linked, %d failed, in %.1f ms%n", n, failed,
            ns / 1e6);
    }
}

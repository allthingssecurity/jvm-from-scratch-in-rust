import java.lang.ref.Cleaner;
import java.util.TreeSet;

// The threads a JVM starts for itself, by name, as Thread.getAllStackTraces
// sees them (it asks the VM for every thread, Thread.getThreads). Using a
// Cleaner first starts the JDK's shared one.
public class SystemThreads {
    public static void main(String[] args) {
        Cleaner.create().register(new Object(), () -> {});
        TreeSet<String> names = new TreeSet<>();
        for (Thread t : Thread.getAllStackTraces().keySet()) {
            names.add(t.getName() + (t.isDaemon() ? " (daemon)" : ""));
        }
        names.forEach(System.out::println);
    }
}

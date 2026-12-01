import java.lang.ref.Cleaner;

// java.lang.ref.Cleaner runs an action once its object is phantom
// reachable. The action runs on the cleaner's own thread.
public class Clean {
    static volatile boolean cleaned;

    public static void main(String[] args) throws Exception {
        Cleaner cleaner = Cleaner.create();
        Object o = new Object();
        cleaner.register(o, () -> cleaned = true);
        o = null;
        for (int i = 0; i < 100 && !cleaned; i++) {
            System.gc();
            Thread.sleep(20);
        }
        System.out.println("cleaner action ran: " + cleaned);
    }
}

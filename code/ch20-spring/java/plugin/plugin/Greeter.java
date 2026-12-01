package plugin;

/** Loaded by a loader of the program's own; its references go there. */
public class Greeter implements Runnable {
    static int made;

    public Greeter() {
        made++;
    }

    @Override
    public String toString() {
        return Helper.greet(getClass().getClassLoader().getName())
                + ", made " + made;
    }

    @Override
    public void run() {
        java.util.List.of(1, 2, 3).forEach(n -> Helper.add(n));
        System.out.println("a lambda in it: " + Helper.total);
    }

    public void missing() {
        new Missing();
    }
}

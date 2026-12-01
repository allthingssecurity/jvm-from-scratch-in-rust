package plugin;

/** Found by resolution from Greeter, through Greeter's loader. */
public class Helper {
    static int total;

    static String greet(String who) {
        return "hello from loader " + who;
    }

    static void add(int n) {
        total += n;
    }
}

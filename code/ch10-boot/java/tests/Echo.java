// main's String[] holds the command line's arguments.
public class Echo {
    public static void main(String[] args) {
        System.out.println(args.length + " arguments");
        for (String a : args) {
            System.out.println("[" + a + "]");
        }
    }
}

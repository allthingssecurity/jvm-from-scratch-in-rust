// String concatenation of every kind of value. javac turns each + chain
// into one invokedynamic whose recipe has the constants built in.
public class Concats {
    public static void main(String[] args) {
        int i = args.length + 42;
        long l = 1L << 40;
        double d = 2.5;
        char c = 'x';
        boolean b = true;
        Object o = null;
        String s = "pi";
        System.out.println("i=" + i + " l=" + l + " d=" + d + " c=" + c);
        System.out.println(b + "/" + o + "/" + s + "/" + (s + i));
        System.out.println("\u0001 and \u0002 are tags in the recipe: " + i);
        String all = "";
        for (int k = 0; k < 3; k++) {
            all += k + ",";
        }
        System.out.println(all);
    }
}

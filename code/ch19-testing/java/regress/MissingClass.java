/**
 * A class that javac saw and the JVM cannot find (regress.sh deletes
 * pkg/Gone.class after compiling). HotSpot names it in the internal form,
 * with slashes, and gives the class loader's ClassNotFoundException as
 * the cause.
 */
public class MissingClass {
    public static void main(String[] args) {
        try {
            System.out.println(new pkg.Gone());
        } catch (NoClassDefFoundError e) {
            System.out.println(e.getMessage());
            Throwable c = e.getCause();
            System.out.println(c == null ? "no cause"
                : c.getClass().getName() + ": " + c.getMessage());
        }
    }
}

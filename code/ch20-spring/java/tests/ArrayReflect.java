import java.lang.reflect.Array;

/** java.lang.reflect.Array.get and set, with boxing and widening. */
public class ArrayReflect {
    public static void main(String[] args) {
        // Spring's Bindable.box: the default value of a primitive.
        for (Class<?> c : new Class<?>[] {int.class, boolean.class,
                char.class, double.class, long.class, byte.class}) {
            Object v = Array.get(Array.newInstance(c, 1), 0);
            System.out.println(c + " -> " + v.getClass().getName()
                + " " + (c == char.class ? (int) (Character) v : v));
        }
        long[] longs = new long[2];
        Array.set(longs, 0, 7);
        Array.set(longs, 1, (byte) -3);
        double[] ds = new double[1];
        Array.set(ds, 0, 1.5f);
        System.out.println(longs[0] + " " + longs[1] + " " + ds[0]);
        Object[] strings = new String[1];
        Array.set(strings, 0, "ok");
        System.out.println(Array.get(strings, 0));
        String[] tries = {"int into short[]", "Integer into String[]",
            "null into int[]", "index 3"};
        for (String what : tries) {
            try {
                switch (what) {
                    case "int into short[]" -> Array.set(new short[1], 0, 1);
                    case "Integer into String[]" ->
                        Array.set(new String[1], 0, 1);
                    case "null into int[]" -> Array.set(new int[1], 0, null);
                    default -> Array.get(new int[2], 3);
                }
                System.out.println(what + ": no exception");
            } catch (RuntimeException e) {
                System.out.println(what + ": " + e.getClass().getName()
                    + " " + e.getMessage());
            }
        }
    }
}

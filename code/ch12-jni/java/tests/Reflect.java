import java.lang.annotation.Retention;
import java.lang.annotation.RetentionPolicy;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.util.Arrays;
import java.util.Comparator;

// Core reflection: members listed, a constructor, methods and fields
// used through their objects, an annotation read back.
public class Reflect {
    @Retention(RetentionPolicy.RUNTIME)
    @interface Note {
        String value();
        int weight() default 1;
    }

    static class Point {
        private int x;
        public final int y;
        static String name = "point";

        Point(int x, int y) {
            this.x = x;
            this.y = y;
        }

        @Note("distance")
        public double dist(Point o) {
            return Math.hypot(x - o.x, y - o.y);
        }

        private String secret() {
            return "x is " + x;
        }

        public static int twice(int v) {
            return 2 * v;
        }

        public void fail() {
            throw new IllegalStateException("from a reflected call");
        }
    }

    public static void main(String[] args) throws Exception {
        Class<?> c = Class.forName("Reflect$Point");
        Method[] ms = c.getDeclaredMethods();
        Arrays.sort(ms, Comparator.comparing(Method::getName));
        for (Method m : ms) {
            System.out.println("method " + m);
        }
        Field[] fs = c.getDeclaredFields();
        Arrays.sort(fs, Comparator.comparing(Field::getName));
        for (Field f : fs) {
            System.out.println("field " + f);
        }
        for (Constructor<?> k : c.getDeclaredConstructors()) {
            System.out.println("constructor " + k);
        }
        Constructor<?> k = c.getDeclaredConstructor(int.class, int.class);
        Object p = k.newInstance(3, 4);
        Object q = k.newInstance(0, 0);
        Method dist = c.getMethod("dist", c);
        System.out.println("dist = " + dist.invoke(p, q));
        Note n = dist.getAnnotation(Note.class);
        System.out.println("@Note(" + n.value() + ", " + n.weight() + ")");
        System.out.println("twice = "
            + c.getMethod("twice", int.class).invoke(null, 21));
        Field x = c.getDeclaredField("x");
        x.setAccessible(true);
        x.setInt(p, 30);
        System.out.println("x = " + x.getInt(p) + ", y = "
            + c.getField("y").get(p));
        System.out.println("name = " + c.getDeclaredField("name").get(null));
        Method secret = c.getDeclaredMethod("secret");
        secret.setAccessible(true);
        System.out.println("secret() = " + secret.invoke(p));
        try {
            c.getMethod("fail").invoke(p);
        } catch (InvocationTargetException e) {
            System.out.println("cause: " + e.getCause());
        }
        try {
            String.class.getDeclaredField("value").setAccessible(true);
        } catch (RuntimeException e) {
            System.out.println(e.getClass().getName());
        }
    }
}

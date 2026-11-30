// java.lang.Class objects: one per class, made by the VM.
import java.lang.reflect.Modifier;

public class Classes {
    static class Inner {}
    interface Shape {}

    public static void main(String[] args) throws Exception {
        System.out.println(Classes.class.getName());
        System.out.println(int[][].class.getName());
        System.out.println(String[].class.getName());
        System.out.println(int.class.getName() + " " + void.class);
        System.out.println("x".getClass() == String.class);
        System.out.println(Integer.class.getSuperclass().getName());
        System.out.println(Shape.class.isInterface() + " "
            + int.class.isPrimitive() + " " + long[].class.isArray());
        System.out.println(int[].class.getComponentType());
        System.out.println(Inner.class.getName() + " "
            + Inner.class.getSimpleName());
        System.out.println(Modifier.toString(Inner.class.getModifiers()));
        System.out.println(Modifier.toString(String[].class.getModifiers()));
        Object anon = new Object() {};
        System.out.println(anon.getClass().getName());
        Class<?> c = Class.forName("java.util.ArrayList");
        System.out.println(c.getName() + " "
            + java.util.List.class.isAssignableFrom(c));
        System.out.println(c.isInstance(new java.util.ArrayList<String>()));
        Object o = new Object();
        System.out.println(o.hashCode() == System.identityHashCode(o));
        System.out.println(o.hashCode() == o.hashCode());
        System.out.println(o.toString().startsWith("java.lang.Object@"));
        try {
            Class.forName("no.such.Thing");
        } catch (ClassNotFoundException e) {
            System.out.println(e);
        }
    }
}

import java.lang.invoke.MethodType;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.nio.file.Files;
import java.nio.file.Path;

/**
 * Reads "time class.method kind" lines (the natives HotSpot bound, in
 * order) and prints "class method descriptor kind" for each native
 * method of that name, class in internal form: what cortado's
 * natives::lookup takes.
 */
public class NativeDescs {
    public static void main(String[] a) throws Exception {
        for (String line : Files.readAllLines(Path.of(a[0]))) {
            String[] w = line.trim().split(" ");
            String q = w[1], kind = w.length > 2 ? " " + w[2] : "";
            int dot = q.lastIndexOf('.');
            String cn = q.substring(0, dot), mn = q.substring(dot + 1);
            Class<?> c = Class.forName(cn, false,
                ClassLoader.getSystemClassLoader());
            boolean found = false;
            for (Method m : c.getDeclaredMethods()) {
                if (!m.getName().equals(mn)
                        || !Modifier.isNative(m.getModifiers())) continue;
                String d = MethodType.methodType(m.getReturnType(),
                    m.getParameterTypes()).toMethodDescriptorString();
                System.out.println(cn.replace('.', '/') + " " + mn + " " + d
                    + kind);
                found = true;
            }
            if (!found) System.out.println(cn.replace('.', '/') + " " + mn
                + " ?" + kind);
        }
    }
}

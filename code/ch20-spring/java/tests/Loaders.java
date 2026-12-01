import java.lang.reflect.InvocationTargetException;
import java.nio.file.Files;
import java.nio.file.Path;

/** Class loaders of the program's own: two loaders over one directory. */
public class Loaders {
    /** Classes from one directory, after asking the parent. */
    static class DirLoader extends ClassLoader {
        private final Path dir;
        int found;

        DirLoader(String name, Path dir) {
            super(name, Loaders.class.getClassLoader());
            this.dir = dir;
        }

        @Override
        protected Class<?> findClass(String name)
                throws ClassNotFoundException {
            Path p = dir.resolve(name.replace('.', '/') + ".class");
            try {
                byte[] b = Files.readAllBytes(p);
                found++;
                return defineClass(name, b, 0, b.length);
            } catch (java.io.IOException e) {
                throw new ClassNotFoundException(name);
            }
        }
    }

    public static void main(String[] args) throws Exception {
        Path dir = Path.of(args[0]);
        DirLoader a = new DirLoader("a", dir);
        DirLoader b = new DirLoader("b", dir);
        Class<?> ga = a.loadClass("plugin.Greeter");
        Class<?> gb = b.loadClass("plugin.Greeter");
        System.out.println("defined by: " + ga.getClassLoader().getName()
                + ", " + gb.getClassLoader().getName());
        System.out.println("one name, two classes: " + (ga != gb));
        Object x = ga.getDeclaredConstructor().newInstance();
        ga.getDeclaredConstructor().newInstance();
        Object y = gb.getDeclaredConstructor().newInstance();
        System.out.println(x);
        System.out.println(y);
        ((Runnable) x).run();
        System.out.println("classes a defined: " + a.found
                + ", b: " + b.found);
        Class<?> h = Class.forName("plugin.Helper", false, a);
        System.out.println("forName through a: "
                + (h.getClassLoader() == a));
        System.out.println("a's Helper is not b's: "
                + (h != Class.forName("plugin.Helper", false, b)));
        try {
            ga.getMethod("missing").invoke(x);
        } catch (InvocationTargetException e) {
            System.out.println("missing: " + e.getCause());
        }
        String where = Loaders.class.getProtectionDomain().getCodeSource()
                .getLocation().getPath();
        System.out.println("Loaders came from: "
                + where.substring(where.indexOf("/out/")));
    }
}

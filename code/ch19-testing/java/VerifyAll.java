import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;

/**
 * HotSpot's verdict on each mutated class file in DIR (the *.bin files
 * that cfuzz sample wrote), one line each, in the format of cfuzz's
 * cortado.txt: "00012 ok" or "00012 java.lang.VerifyError: headline |
 * Location: ... | Reason: ...". Each file is defined by a fresh class
 * loader, which also defines the program's other classes from CLASSES
 * itself (child first): classes of one package must share a loader to
 * share a runtime package (JVMS 5.3), or package-private superclasses
 * and sealed hierarchies fail before the verifier runs. Then the class
 * is linked: getDeclaredMethods links it first (jvm.cpp,
 * get_class_declared_methods_helper), which verifies it.
 * Usage: java VerifyAll CLASSES DIR
 */
public class VerifyAll {
    static class One extends ClassLoader {
        final Path classes;
        One(Path classes) {
            super(ClassLoader.getPlatformClassLoader());
            this.classes = classes;
        }
        Class<?> define(byte[] b) { return defineClass(null, b, 0, b.length); }
        @Override
        protected Class<?> loadClass(String name, boolean resolve)
                throws ClassNotFoundException {
            synchronized (getClassLoadingLock(name)) {
                Class<?> c = findLoadedClass(name);
                if (c != null) return c;
                Path f = classes.resolve(name.replace('.', '/') + ".class");
                if (Files.exists(f)) {
                    try {
                        byte[] b = Files.readAllBytes(f);
                        return defineClass(name, b, 0, b.length);
                    } catch (java.io.IOException e) {
                        throw new ClassNotFoundException(name, e);
                    }
                }
                return super.loadClass(name, resolve);
            }
        }
    }

    static String flat(String m) {
        if (m == null) return "";
        StringBuilder sb = new StringBuilder();
        for (String l : m.split("\n")) {
            String t = l.trim();
            if (t.equals("Current Frame:") || t.equals("Stackmap Frame:")
                    || t.equals("Bytecode:")) break;
            if (t.isEmpty() || t.equals("Exception Details:")) continue;
            if (sb.length() > 0) sb.append(" | ");
            sb.append(t);
        }
        return sb.toString();
    }

    public static void main(String[] args) throws Exception {
        Path classes = Path.of(args[0]);
        List<Path> files;
        try (var s = Files.list(Path.of(args[1]))) {
            files = s.filter(p -> p.toString().endsWith(".bin"))
                .sorted().toList();
        }
        for (Path f : files) {
            String name = f.getFileName().toString().replace(".bin", "");
            String v;
            try {
                Class<?> c = new One(classes).define(Files.readAllBytes(f));
                c.getDeclaredMethods();
                v = "ok";
            } catch (Throwable t) {
                v = t.getClass().getName() + ": " + flat(t.getMessage());
            }
            System.out.println(name + " " + v);
        }
    }
}

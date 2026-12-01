import java.sql.Connection;

// The module graph as programs see it: the module and loader of
// classes from java.base, a platform module and the class path.
public class Modules {
    public static void main(String[] args) throws Exception {
        System.out.println(String.class.getModule());
        System.out.println(Connection.class.getModule());
        System.out.println(Modules.class.getModule().isNamed());
        System.out.println(Connection.class.getClassLoader().getName());
        System.out.println(Modules.class.getClassLoader().getName());
        System.out.println(ModuleLayer.boot().modules().size()
            + " modules in the boot layer");
        Module base = Object.class.getModule();
        System.out.println(base.isExported("java.lang") + " "
            + base.isExported("jdk.internal.misc"));
        System.out.println(base.getDescriptor().exports().size()
            + " packages exported by java.base");
        System.out.println(Thread.currentThread().getContextClassLoader()
            == ClassLoader.getSystemClassLoader());
    }
}

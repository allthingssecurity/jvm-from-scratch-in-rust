// System properties, from the VM and from the platform.
public class Props {
    public static void main(String[] args) {
        String[] keys = {"java.version", "java.specification.version",
            "java.vm.specification.version", "os.name", "os.arch",
            "file.encoding", "native.encoding", "stdout.encoding",
            "sun.jnu.encoding", "path.separator", "user.language",
            "java.home", "java.io.tmpdir"};
        for (String k : keys) {
            System.out.println(k + "=" + System.getProperty(k));
        }
        System.out.println(System.lineSeparator().equals("\n"));
    }
}

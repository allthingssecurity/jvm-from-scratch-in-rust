// Compiled with --add-exports java.base/jdk.internal.misc=ALL-UNNAMED,
// run without it: the VM refuses the reference when it resolves it.
public class Access {
    public static void main(String[] args) {
        try {
            System.out.println(jdk.internal.misc.VM.isBooted());
        } catch (IllegalAccessError e) {
            String m = e.getMessage();
            System.out.println(m.replaceAll("@0x[0-9a-f]+", "@0x..."));
        }
    }
}

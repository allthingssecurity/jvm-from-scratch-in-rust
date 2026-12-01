import java.lang.reflect.Parameter;
import java.util.Arrays;
import java.util.stream.Collectors;

/** Parameter names with and without the MethodParameters attribute. */
public class Params {
    public Params(String greeting, final int times) {}

    public static long add(long left, long right) {
        return left + right;
    }

    public static void main(String[] args) throws Exception {
        show(Params.class.getMethod("add", long.class, long.class)
            .getParameters());
        show(Params.class.getConstructor(String.class, int.class)
            .getParameters());
        // java.base is compiled without -parameters: names are made up.
        show(String.class.getMethod("indexOf", String.class, int.class)
            .getParameters());
    }

    static void show(Parameter[] ps) {
        System.out.println(Arrays.stream(ps).map(p -> p.getName() + "/"
            + p.isNamePresent() + "/" + p.getModifiers())
            .collect(Collectors.joining(" ")));
    }
}

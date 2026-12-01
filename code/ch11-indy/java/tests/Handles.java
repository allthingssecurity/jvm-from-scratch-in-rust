import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.invoke.VarHandle;

// Method handles used directly: lookups, invokeExact and invoke,
// combinators, and a VarHandle.
public class Handles {
    int count;

    static int add(int a, int b) {
        return a + b;
    }

    static int twice(int x) {
        return 2 * x;
    }

    String greet(String who) {
        return "hello " + who;
    }

    public static void main(String[] args) throws Throwable {
        MethodHandles.Lookup lookup = MethodHandles.lookup();
        MethodHandle add = lookup.findStatic(Handles.class, "add",
            MethodType.methodType(int.class, int.class, int.class));
        int three = (int) add.invokeExact(1, 2);
        System.out.println(three);
        // invoke converts: Integer arguments, an Object result.
        Object five = add.invoke(Integer.valueOf(2), Integer.valueOf(3));
        System.out.println(five);
        MethodHandle greet = lookup.findVirtual(Handles.class, "greet",
            MethodType.methodType(String.class, String.class));
        System.out.println((String) greet.invokeExact(new Handles(), "you"));
        MethodHandle bound = greet.bindTo(new Handles());
        System.out.println((String) bound.invokeExact("bound"));
        MethodHandle concat = lookup.findVirtual(String.class, "concat",
            MethodType.methodType(String.class, String.class));
        MethodHandle prefix = MethodHandles.insertArguments(concat, 0, ">");
        System.out.println((String) prefix.invokeExact("inserted"));
        MethodHandle len = lookup.findVirtual(String.class, "length",
            MethodType.methodType(int.class));
        MethodHandle twice = MethodHandles.filterReturnValue(len,
            lookup.findStatic(Handles.class, "twice",
                MethodType.methodType(int.class, int.class)));
        System.out.println((int) twice.invokeExact("four"));
        // An interface method: called through linkToInterface.
        MethodHandle csLen = lookup.findVirtual(CharSequence.class,
            "length", MethodType.methodType(int.class));
        System.out.println((int) csLen.invokeExact((CharSequence) "nine"));
        MethodHandle ctor = lookup.findConstructor(StringBuilder.class,
            MethodType.methodType(void.class, String.class));
        System.out.println(ctor.invoke("built").toString());
        VarHandle count = lookup.findVarHandle(Handles.class, "count",
            int.class);
        Handles h = new Handles();
        System.out.println(count.compareAndSet(h, 0, 7) + " " + h.count);
        System.out.println(count.getAndAdd(h, 3) + " " + h.count);
        MethodHandle k = MethodHandles.constant(String.class, "constant");
        System.out.println((String) k.invokeExact());
    }
}

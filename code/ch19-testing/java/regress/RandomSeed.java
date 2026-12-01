/**
 * Regression test for the first bug the differential tester found: on
 * cortado of chapter 14, java.util.Random's static initializer stopped
 * the VM ("Unsafe on a java.lang.reflect.Field is not implemented"),
 * since it asks Unsafe.objectFieldOffset(Field) for the offset of its
 * seed. Also the static variants, through a field of our own and
 * sun.misc.Unsafe (which jdk.unsupported opens to everyone).
 */
public class RandomSeed {
    static long counter = 42;

    public static void main(String[] args) throws Exception {
        java.util.Random r = new java.util.Random(19);
        System.out.println(r.nextInt(1000) + " " + r.nextLong() + " "
            + r.nextDouble() + " " + r.nextGaussian());
        var f = sun.misc.Unsafe.class.getDeclaredField("theUnsafe");
        f.setAccessible(true);
        var u = (sun.misc.Unsafe) f.get(null);
        var c = RandomSeed.class.getDeclaredField("counter");
        Object base = u.staticFieldBase(c);
        long off = u.staticFieldOffset(c);
        System.out.println(u.getLong(base, off));
        u.putLong(base, off, 7);
        System.out.println(counter);
        try {
            u.objectFieldOffset(c);
        } catch (IllegalArgumentException e) {
            System.out.println("static field: " + e);
        }
    }
}

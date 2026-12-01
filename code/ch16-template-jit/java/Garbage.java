// Ten million small arrays, each made by a method hot enough to compile:
// the only instruction of the program that allocates runs compiled, so
// the only GC points it reaches are compiled code's.
public class Garbage {
    static int[] make(int i) {
        int[] a = new int[16];
        a[i & 15] = i;
        return a;
    }

    public static void main(String[] args) {
        long sum = 0;
        for (int i = 0; i < 10_000_000; i++) {
            sum += make(i)[i & 15];
        }
        System.out.println(sum);
    }
}

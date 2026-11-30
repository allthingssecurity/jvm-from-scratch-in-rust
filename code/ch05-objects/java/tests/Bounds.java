// An index one past the end.
public class Bounds {
    public static void main(String[] args) {
        int[] a = new int[5];
        for (int i = 0; i <= a.length; i++) {
            a[i] = i;
        }
        Out.println(a[4]);
    }
}

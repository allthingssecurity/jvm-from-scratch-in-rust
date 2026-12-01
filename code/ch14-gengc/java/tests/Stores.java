// Reference stores and nothing else: 50 million of them into one
// array, with no allocation in the loop. What the write barrier costs.
public class Stores {
    public static void main(String[] args) {
        Object[] a = new Object[1024];
        Object x = new Object();
        Object y = new Object();
        for (int i = 0; i < 50_000_000; i++) {
            a[i & 1023] = (i & 1) == 0 ? x : y;
        }
        System.out.println(a[0] == x);
    }
}

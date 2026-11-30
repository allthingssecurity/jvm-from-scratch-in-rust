import java.util.ArrayDeque;

// ArrayDeque is plain Java, until it grows: then it calls Arrays.copyOf,
// and java.util.Arrays's initializer asks its Class object whether
// assertions are enabled. Class objects arrive with chapter 10.
public class StopsAt {
    public static void main(String[] args) {
        ArrayDeque<int[]> stack = new ArrayDeque<>();
        for (int i = 0; i < 20; i++) {
            stack.push(new int[] {i});
        }
        Out.println(stack.size());
    }
}

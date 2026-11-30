// How deep can HotSpot recurse before StackOverflowError? This one runs
// on HotSpot only: it catches the error (chapter 7) and counts in a
// static field (chapter 5). Deep.java is the same recursion for cortado.
public class HowDeep {
    static int depth;

    static int down(int n) {
        depth++;
        return down(n + 1) + 1;
    }

    public static void main(String[] args) {
        try {
            down(0);
        } catch (StackOverflowError e) {
            System.out.println(depth);
        }
    }
}

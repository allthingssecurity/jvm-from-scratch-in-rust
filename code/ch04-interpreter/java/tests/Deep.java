// Recursion with no end.
public class Deep {
    static int down(int n) {
        return down(n + 1) + 1;
    }

    public static void main(String[] args) {
        Out.println(down(0));
    }
}

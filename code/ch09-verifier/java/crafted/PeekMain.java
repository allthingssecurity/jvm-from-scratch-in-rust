public class PeekMain {
    public static void main(String[] args) {
        int seen = 0;
        int secret = 4242;
        seen = Peek.below();
        Out.println(seen);
    }
}

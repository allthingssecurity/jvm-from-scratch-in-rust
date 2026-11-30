// Every exception the VM throws, caught and printed with its message and
// stack trace.
public class Messages {
    static int k;

    static void run(int i) {
        Object o = new Messages();
        int[] a = new int[2];
        switch (i) {
            case 0 -> k = 1 / k;
            case 1 -> k = (int) (5L % (long) k);
            case 2 -> a[2] = 1;
            case 3 -> k = a[-1];
            case 4 -> a = new int[k - 1];
            case 5 -> k = new long[2][k - 3].length;
            case 6 -> k = ((Problem) o).code;
            case 7 -> {
                Object[] os = new Messages[1];
                os[0] = new Problem(1);
            }
            default -> throw new Problem(i);
        }
    }

    public static void main(String[] args) {
        for (int i = 0; i < 9; i++) {
            try {
                run(i);
            } catch (RuntimeException e) {
                e.printStackTrace();
            }
        }
    }
}

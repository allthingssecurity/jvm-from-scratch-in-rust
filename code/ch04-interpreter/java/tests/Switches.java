// tableswitch (dense keys) and lookupswitch (sparse keys).
public class Switches {
    static int dense(int k) {
        switch (k) {
            case -1: return 10;
            case 0: return 20;
            case 1: return 30;
            case 2: return 40;
            case 3: return 50;
            default: return -1;
        }
    }

    static int sparse(int k) {
        switch (k) {
            case Integer.MIN_VALUE: return 1;
            case -1000: return 2;
            case 7: return 3;
            case 4096: return 4;
            case 1000000: return 5;
            case Integer.MAX_VALUE: return 6;
            default: return 0;
        }
    }

    public static void main(String[] args) {
        for (int k = -3; k <= 5; k++) {
            Out.println(dense(k));
        }
        Out.println(sparse(Integer.MIN_VALUE));
        Out.println(sparse(-1000));
        Out.println(sparse(7));
        Out.println(sparse(8));
        Out.println(sparse(4096));
        Out.println(sparse(1000000));
        Out.println(sparse(Integer.MAX_VALUE));
        Out.println(sparse(0));
    }
}

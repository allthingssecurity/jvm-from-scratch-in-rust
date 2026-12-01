import java.util.ArrayList;

// The Havlak hang, made small (chapter 19). A live old object near the
// top of the heap, and more live young objects than fit above it: before
// the fix, cortado's full collection would not promote them into the
// old generation's free chunks, eden stayed full, and every allocation
// collected again (10,379 full collections, 53 s; HotSpot Serial, whose
// full collection compacts, takes 0.1 s). Prints only what the JLS fixes:
// how many arrays fill the heap depends on -Xmx and is not printed.
public class Pinned {
    static final class Node {
        Node next;
        int a, b, c, d;
    }

    public static void main(String[] args) {
        int churn = args.length > 0 ? Integer.parseInt(args[0]) : 20000;
        ArrayList<byte[]> big = new ArrayList<>();
        try {
            while (true) {
                big.add(new byte[1_200_000]);
            }
        } catch (OutOfMemoryError e) {
            // the old generation is full up to -Xmx
        }
        byte[] pin = big.get(big.size() - 1);
        boolean filled = big.size() > 1;
        big = null;
        Node head = null;
        for (int i = 0; i < 60_000; i++) {
            Node x = new Node();
            x.next = head;
            head = x;
        }
        long sum = 0;
        for (int i = 0; i < churn; i++) {
            Node x = new Node();
            x.a = i;
            sum += x.a;
        }
        int len = 0;
        for (Node x = head; x != null; x = x.next) {
            len++;
        }
        System.out.println("heap filled: " + filled + ", list " + len
            + ", pin " + pin.length + ", sum " + sum);
    }
}

// Old objects that point at young ones through a field. The nodes in
// `old` are promoted by System.gc(); then, round after round, link()
// stores a new, young node into each of them, garbage makes young
// collections run, and link() clears them again. A putfield of a
// reference must mark the card of the object it writes (chapter 14),
// compiled or not, or a young collection misses the only reference to a
// young node.
public class Links {
    static final class Node {
        Node next;
        int value;

        Node(int value) {
            this.value = value;
        }
    }

    static void link(Node a, Node b) {
        a.next = b;
    }

    // Enough garbage for a young collection every few calls.
    static void garbage() {
        for (int k = 0; k < 2000; k++) {
            int[] g = new int[64];
            g[k & 63] = k;
        }
    }

    public static void main(String[] args) {
        Node[] old = new Node[1000];
        for (int i = 0; i < old.length; i++) {
            old[i] = new Node(i);
        }
        System.gc();
        long sum = 0;
        for (int round = 0; round < 100; round++) {
            for (int i = 0; i < old.length; i++) {
                link(old[i], new Node(round * 1000 + i));
            }
            garbage();
            for (Node n : old) {
                sum += n.next.value;
            }
            // Unlinked, the old nodes point at nothing young: the next
            // young collection leaves their cards clean.
            for (Node n : old) {
                link(n, null);
            }
            garbage();
        }
        System.out.println("sum of the young nodes: " + sum);
    }
}

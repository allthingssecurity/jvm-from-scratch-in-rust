// A cache that lives long and keeps changing: 100,000 entries, the
// array and most entries old, while new entries replace random old ones.
// Every replacement stores a young object into an old array: what the
// card table and the write barrier are for.
public class Cache {
    static final class Entry {
        final int key;
        final int[] value;

        Entry(int key) {
            this.key = key;
            this.value = new int[] {key, key * 2, key * 3};
        }
    }

    public static void main(String[] args) {
        int rounds = args.length > 0 ? Integer.parseInt(args[0]) : 2_000_000;
        Entry[] cache = new Entry[100_000];
        for (int i = 0; i < cache.length; i++) {
            cache[i] = new Entry(i);
        }
        int seed = 42;
        long sum = 0;
        for (int i = 0; i < rounds; i++) {
            seed = seed * 1103515245 + 12345;
            int slot = (seed >>> 8) % cache.length;
            Entry e = cache[slot];
            sum += e.value[1] - e.key;
            cache[slot] = new Entry(e.key + 1);
        }
        long check = 0;
        for (Entry e : cache) {
            check += e.value[2] - 3L * e.key;
        }
        System.out.println("sum " + sum + ", check " + check);
    }
}

// A real program: counts the words of a text with the JDK's collections
// and prints them sorted, most frequent first.
import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

public class WordCount {
    static final String TEXT =
        "the quick brown fox jumps over the lazy dog the dog sleeps "
        + "and the fox runs over the hill and the dog does not care";

    static class ByCount implements Comparator<Map.Entry<String, Integer>> {
        public int compare(Map.Entry<String, Integer> a,
                           Map.Entry<String, Integer> b) {
            int c = b.getValue().compareTo(a.getValue());
            return c != 0 ? c : a.getKey().compareTo(b.getKey());
        }
    }

    public static void main(String[] args) {
        Map<String, Integer> counts = new HashMap<>();
        for (String w : TEXT.split(" ")) {
            Integer n = counts.get(w);
            counts.put(w, n == null ? 1 : n + 1);
        }
        List<Map.Entry<String, Integer>> all =
            new ArrayList<>(counts.entrySet());
        Collections.sort(all, new ByCount());
        StringBuilder out = new StringBuilder();
        for (Map.Entry<String, Integer> e : all.subList(0, 5)) {
            out.append(e.getKey());
            for (int i = e.getKey().length(); i < 7; i++) {
                out.append(' ');
            }
            out.append(e.getValue()).append('\n');
        }
        System.out.print(out);
        System.out.println(counts.size() + " different words");
    }
}

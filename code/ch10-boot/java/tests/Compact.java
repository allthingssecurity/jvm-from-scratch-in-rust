// Makes 10,000 strings of 100 chars each, all Latin-1 or all UTF-16,
// and keeps them: run with -Xtrace:heap to see what they take.
public class Compact {
    public static void main(String[] args) {
        char ch = args.length > 0 && args[0].equals("utf16") ? 'π' : 'e';
        char[] chars = new char[100];
        java.util.Arrays.fill(chars, ch);
        String[] keep = new String[10_000];
        for (int i = 0; i < keep.length; i++) {
            keep[i] = new String(chars);
        }
        System.out.println(keep.length + " strings of " + keep[0].length()
            + " chars");
    }
}

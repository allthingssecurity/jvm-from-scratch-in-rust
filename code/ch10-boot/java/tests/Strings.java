// Strings since JDK 9: a byte[] and a coder, Latin-1 when every char
// fits in a byte (JEP 254). Literals are interned.
public class Strings {
    public static void main(String[] args) {
        String a = "hello";
        String b = "hel" + "lo"; // javac folds this into one literal
        String c = new String(a);
        System.out.println(a == b);
        System.out.println(a == c);
        System.out.println(a == c.intern());
        System.out.println(a.equals(c) + " " + a.hashCode());
        String latin = "café";
        String greek = "πr²";
        String smile = "😀";
        System.out.println(latin + " " + latin.length() + " "
            + latin.toUpperCase());
        System.out.println(greek + " " + greek.length() + " "
            + greek.toUpperCase());
        System.out.println(smile + " " + smile.length() + " "
            + smile.codePointCount(0, smile.length()));
        System.out.println((latin + greek).length());
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < 5; i++) {
            sb.append(i).append(',');
        }
        sb.setLength(sb.length() - 1);
        System.out.println(sb.reverse());
        System.out.println(String.valueOf(3.25) + " " + Long.MAX_VALUE
            + " " + Integer.toHexString(-1) + " " + (char) 960);
        System.out.println("a,b,,c".split(",").length);
        System.out.println(String.join("-", "x", "y", "z"));
    }
}

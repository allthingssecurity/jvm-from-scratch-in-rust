// String.format parses its format with java.util.regex, whose classes
// use lambdas: invokedynamic inside java.base.
public class Formatted {
    public static void main(String[] args) {
        System.out.println(String.format("%-6s|%5.2f|", "pi", Math.PI));
    }
}

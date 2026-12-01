import java.util.List;
import java.util.stream.Collectors;
import java.util.stream.IntStream;

// The streams library: lambdas, method references and a lot of JDK code.
public class Streams {
    public static void main(String[] args) {
        System.out.println(IntStream.rangeClosed(1, 100).sum());
        List<String> words = List.of("indy", "lambda", "handle", "condy");
        System.out.println(words.stream()
            .filter(w -> w.length() > 4)
            .map(String::toUpperCase)
            .collect(Collectors.joining(", ", "[", "]")));
        System.out.println(words.stream()
            .collect(Collectors.groupingBy(String::length,
                Collectors.counting())));
    }
}

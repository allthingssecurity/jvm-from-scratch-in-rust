// Allocates 10 million small objects and keeps none of them.
public class Churn {
    int a;
    int b;

    public static void main(String[] args) {
        long sum = 0;
        for (int i = 0; i < 10_000_000; i++) {
            Churn c = new Churn();
            c.a = i;
            c.b = i & 7;
            sum += c.a + c.b;
            if (i % 1_000_000 == 0) {
                Out.println(i);
            }
        }
        Out.println(sum);
    }
}

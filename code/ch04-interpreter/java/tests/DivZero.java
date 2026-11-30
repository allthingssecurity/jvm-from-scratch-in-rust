// What happens on an integer division by zero.
public class DivZero {
    static int divide(int a, int b) {
        return a / b;
    }

    public static void main(String[] args) {
        Out.println(divide(10, 3));
        Out.println(divide(10, 0));
        Out.println(42);
    }
}

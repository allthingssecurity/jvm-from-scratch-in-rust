// CircleA's superclass is CircleB and CircleB's is CircleA: javac refuses
// to compile such a cycle, so compile.sh builds it in two steps
// (circle/v1, circle/v2 and rename.py).
public class Circle {
    public static void main(String[] args) {
        Out.println(new CircleA() != null);
    }
}

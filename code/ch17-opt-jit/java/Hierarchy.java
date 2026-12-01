// Class hierarchy analysis, and what happens when the hierarchy changes
// under compiled code. While only Circle is loaded, Shape.area() has one
// implementation, so step() calls it directly (inlined, no type check).
// Halfway, grow() loads Square: the assumption breaks while step() is
// running (it is waiting for grow() to return), so its code is thrown
// away and the interpreter finishes the call. The output must be the
// same as the interpreter's. grow() is called once at the start, with
// no shapes, so that its call in step() is resolved when step() is
// compiled; it prints, which makes it too big to inline.
abstract class Shape {
    abstract double area();
}

class Circle extends Shape {
    final double r;

    Circle(double r) {
        this.r = r;
    }

    double area() {
        return 3.0 * r * r;
    }
}

class Square extends Shape {
    final double s;

    Square(double s) {
        this.s = s;
    }

    double area() {
        return s * s;
    }
}

public class Hierarchy {
    static final int ROUNDS = 20000;

    static double step(Shape[] shapes, int round) {
        if (round == ROUNDS / 2) {
            grow(shapes);
        }
        double t = 0;
        for (int i = 0; i < shapes.length; i++) {
            t += shapes[i].area();
        }
        return t;
    }

    // Every other shape becomes a Square: the first `new Square` loads
    // and links the class.
    static void grow(Shape[] shapes) {
        int made = 0;
        for (int i = 0; i < shapes.length; i += 2) {
            shapes[i] = new Square(i);
            made++;
        }
        System.out.println("squares: " + made);
    }

    public static void main(String[] args) {
        grow(new Shape[0]);
        Shape[] shapes = new Shape[50];
        for (int i = 0; i < shapes.length; i++) {
            shapes[i] = new Circle(i);
        }
        double before = 0, after = 0;
        for (int round = 0; round < ROUNDS; round++) {
            double t = step(shapes, round);
            if (round < ROUNDS / 2) {
                before += t;
            } else {
                after += t;
            }
        }
        System.out.println(before);
        System.out.println(after);
    }
}

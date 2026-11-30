// Inheritance: a subclass's fields come after its superclass's, and
// constructors chain through invokespecial.
public class Shapes {
    // Static: instance methods need invokevirtual, chapter 6.
    static int area(Square s) {
        return s.side * s.side;
    }

    public static void main(String[] args) {
        Square s = new Square(3, 4, 5);
        Out.println(area(s));
        Out.println(s.x + s.y);
        Shape t = s;
        Out.println(t.x);
        Labelled l = new Labelled(7, 'Q', 2.5);
        Out.println(l.label);
        Out.println(l.weight * l.x);
    }
}

class Shape {
    int x;
    int y;

    Shape(int x, int y) {
        this.x = x;
        this.y = y;
    }
}

class Square extends Shape {
    int side;

    Square(int x, int y, int side) {
        super(x, y);
        this.side = side;
    }

}

class Labelled extends Shape {
    char label;
    double weight;

    Labelled(int x, char label, double weight) {
        super(x, 0);
        this.label = label;
        this.weight = weight;
    }
}

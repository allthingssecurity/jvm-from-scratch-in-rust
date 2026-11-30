// Interfaces: abstract, default, static and private methods, a diamond,
// I.super.m(), and arrays of an interface type.
public class Interfaces {
    public static void main(String[] args) {
        Shape[] shapes = {new Sq(3), new Rect(2, 5), new Tri(4)};
        int total = 0;
        for (int i = 0; i < shapes.length; i++) {
            total += shapes[i].area();
            Out.println(shapes[i].sides());
        }
        Out.println(total);
        Out.println(Shape.unit());
        Out.println(Shape.SCALE);
        Named n = new Sq(5);
        Out.println(n.id());
        Out.println(n.area());
        Both b = new Both();
        Out.println(b.side());
        Out.println(b.both());
        Left l = b;
        Out.println(l.side());
    }

    static int ten() {
        return 10;
    }
}

interface Shape {
    // Not a compile-time constant: the interface has an initializer.
    int SCALE = Interfaces.ten();

    int area();

    default int sides() {
        return corners();
    }

    private int corners() {
        return 4;
    }

    static int unit() {
        return 1;
    }
}

interface Named extends Shape {
    default int id() {
        return area() * 100 + sides();
    }
}

class Sq implements Named {
    int side;

    Sq(int side) {
        this.side = side;
    }

    public int area() {
        return side * side;
    }
}

class Rect implements Shape {
    int w;
    int h;

    Rect(int w, int h) {
        this.w = w;
        this.h = h;
    }

    public int area() {
        return w * h;
    }
}

class Tri implements Shape {
    int base;

    Tri(int base) {
        this.base = base;
    }

    public int area() {
        return base * base / 2;
    }

    public int sides() {
        return 3;
    }
}

// A diamond: Right overrides Left's default, so Right.side is the one
// maximally specific method for Both.
interface Left {
    default int side() {
        return 1;
    }
}

interface Right extends Left {
    default int side() {
        return 2;
    }
}

interface Up {
    default int up() {
        return 30;
    }
}

class Both implements Left, Right, Up {
    int both() {
        return Right.super.side() + Up.super.up();
    }
}

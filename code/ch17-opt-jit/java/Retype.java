// The class hierarchy changes while another thread runs the compiled
// code that assumed it would not. A worker measures the shape in
// `current` again and again; while Circle is the only Shape, measure()
// is compiled with Circle.area() inlined and no type check. Then main
// makes the first Square: linking it throws that code away, and the
// worker, stopped at a safepoint poll, leaves it for the interpreter
// before any Square exists. A worker still in the old code would read
// a Square's side as a Circle's radius: a "wrong" area.
public class Retype {
    abstract static class Shape {
        abstract int area();
    }

    static final class Circle extends Shape {
        final int r;

        Circle(int r) {
            this.r = r;
        }

        int area() {
            return 3 * r * r;
        }
    }

    static final class Square extends Shape {
        final int s;

        Square(int s) {
            this.s = s;
        }

        int area() {
            return s * s;
        }
    }

    static volatile Shape current = new Circle(2);
    static volatile long rounds;

    static int measure(Shape s) {
        return s.area();
    }

    public static void main(String[] args) throws Exception {
        long wait = args.length > 0 ? Long.parseLong(args[0]) : 300_000;
        Thread worker = new Thread(() -> {
            long circles = 0, squares = 0, wrong = 0;
            while (squares < 100_000 && wrong < 1000) {
                int a = measure(current);
                if (a == 12) {
                    circles++;
                } else if (a == 16) {
                    squares++;
                } else {
                    wrong++;
                }
                rounds = circles + squares;
            }
            System.out.println("worker: circles " + (circles >= wait)
                + ", squares " + squares + ", wrong " + wrong);
        }, "worker");
        worker.start();
        while (rounds < wait) {
            Thread.sleep(1);
        }
        current = new Square(4);
        worker.join();
        System.out.println("main: done");
    }
}

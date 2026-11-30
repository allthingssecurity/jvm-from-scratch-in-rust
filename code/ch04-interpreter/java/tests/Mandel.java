// Loop benchmark, doubles: points of a 400 x 300 grid in the Mandelbrot
// set, at most 200 iterations each.
public class Mandel {
    public static void main(String[] args) {
        int w = 400, h = 300, max = 200, inside = 0;
        long iterations = 0;
        for (int y = 0; y < h; y++) {
            double ci = -1.2 + 2.4 * y / h;
            for (int x = 0; x < w; x++) {
                double cr = -2.2 + 3.2 * x / w;
                double zr = 0, zi = 0;
                int i = 0;
                while (i < max && zr * zr + zi * zi <= 4.0) {
                    double t = zr * zr - zi * zi + cr;
                    zi = 2 * zr * zi + ci;
                    zr = t;
                    i++;
                }
                iterations += i;
                if (i == max) inside++;
            }
        }
        Out.println(inside);
        Out.println(iterations);
    }
}

// Arrays of every kind: default values, narrowing stores, lengths,
// arrays of arrays, arrays of objects.
public class Arrays {
    public static void main(String[] args) {
        boolean[] z = new boolean[3];
        byte[] b = new byte[3];
        char[] c = new char[3];
        short[] s = new short[3];
        int[] i = new int[3];
        long[] l = new long[3];
        float[] f = new float[3];
        double[] d = new double[3];
        Point[] p = new Point[3];
        Out.println(z[0]);
        Out.println(b[0] + c[0] + s[0] + i[0] + l[0] + f[0] + d[0]);
        Out.println(p[0] == null);
        int big = 200, neg = -1;
        b[1] = (byte) big;
        c[1] = (char) neg;
        s[1] = (short) 40000;
        z[1] = true;
        l[2] = Long.MIN_VALUE;
        d[2] = 0.1;
        f[2] = 1.5f;
        Out.println(b[1]);
        Out.println((int) c[1]);
        Out.println(s[1]);
        Out.println(z[1]);
        Out.println(l[2]);
        Out.println(d[2] + f[2]);
        Out.println(i.length + l.length);
        int[][] grid = new int[4][5];
        for (int y = 0; y < 4; y++) {
            for (int x = 0; x < 5; x++) {
                grid[y][x] = y * 10 + x;
            }
        }
        Out.println(grid[3][4]);
        Out.println(grid.length * grid[0].length);
        long[][][] cube = new long[2][3][4];
        cube[1][2][3] = 7;
        Out.println(cube[1][2][3] + cube[1].length + cube[1][2].length);
        int[][] ragged = new int[3][];
        for (int k = 0; k < 3; k++) {
            ragged[k] = new int[k + 1];
        }
        Out.println(ragged[2].length);
        Out.println(ragged[0][0]);
        Object[] any = new Point[2];     // covariant: a Point[] as Object[]
        any[1] = new Point();
        Out.println(any[1] != null);
        char[] word = new char[5];
        word[0] = 'h';
        word[1] = 'e';
        word[2] = 'l';
        word[3] = 'l';
        word[4] = 'o';
        for (int k = 0; k < word.length; k++) {
            Out.println(word[k]);
        }
    }
}

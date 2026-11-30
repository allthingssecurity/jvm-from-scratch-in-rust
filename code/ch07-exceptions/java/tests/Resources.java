// try-with-resources: closed in reverse order, and an exception from
// close() is added to the one already on its way out as "suppressed".
public class Resources {
    public static void main(String[] args) throws Exception {
        try (Res a = new Res(1); Res b = new Res(2)) {
            Out.println(3);
        }
        try (Res c = new Res(-4)) {
            throw new Problem(5);
        } catch (Problem p) {
            Out.println(p.code);
            Throwable[] s = p.getSuppressed();
            Out.println(s.length);
            Out.println(((Problem) s[0]).code);
        }
        try (Res d = new Res(-6)) {
            throw new Problem(7);
        }
    }
}

class Res implements AutoCloseable {
    int id;

    Res(int id) {
        this.id = id;
        Out.println(id);
    }

    // A negative id fails to close.
    public void close() {
        Out.println(-id);
        if (id < 0) {
            throw new Problem(-id * 10);
        }
    }
}

package p1;

// m() has package access: only classes in p1 can override it.
public class Base {
    int m() {
        return 1;
    }

    public int callM() {
        return m();
    }
}

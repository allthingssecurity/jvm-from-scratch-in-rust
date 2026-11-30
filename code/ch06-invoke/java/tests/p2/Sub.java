package p2;

// Sub.m() does not override p1.Base.m(): different packages, and
// Base.m() has package access. The two live side by side.
public class Sub extends p1.Base {
    int m() {
        return 2;
    }

    public int callOwn() {
        return m();
    }
}

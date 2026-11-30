// Outer and Outer$Inner are nestmates: Inner may call priv().
public class Outer {
    private int priv() {
        return 6;
    }

    static class Inner {
        int reach(Outer o) {
            return o.priv();
        }
    }
}

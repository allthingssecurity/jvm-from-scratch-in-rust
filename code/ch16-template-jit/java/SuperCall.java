// One Methodref, Base.m, used by an invokespecial (super.m()) and by an
// invokevirtual (x.m() with x declared Base) in the same class. The two
// select different methods, so they must not share one resolution:
// HotSpot keeps two bytecode slots per cache entry. SpecialFirst resolves
// the invokespecial first, VirtualFirst the invokevirtual; each runs 1000
// times, so that the JIT compiles both.
public class SuperCall {
    static class Base {
        String m() {
            return "Base";
        }
    }

    static class SpecialFirst extends Base {
        String m() {
            return "SpecialFirst";
        }

        String both(Base x) {
            String a = super.m();
            String b = x.m();
            return a + " " + b;
        }
    }

    static class VirtualFirst extends Base {
        String m() {
            return "VirtualFirst";
        }

        String both(Base x) {
            String b = x.m();
            String a = super.m();
            return a + " " + b;
        }
    }

    public static void main(String[] args) {
        SpecialFirst s = new SpecialFirst();
        String r = "";
        for (int i = 0; i < 1000; i++) {
            r = s.both(s);
        }
        System.out.println(r);
        VirtualFirst v = new VirtualFirst();
        for (int i = 0; i < 1000; i++) {
            r = v.both(v);
        }
        System.out.println(r);
    }
}

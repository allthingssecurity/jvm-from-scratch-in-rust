// Package access and overriding (JVMS 5.4.5).
public class Packages {
    public static void main(String[] args) {
        p1.Base b = new p1.Base();
        p2.Sub s = new p2.Sub();
        p1.Mid m = new p1.Mid();
        Out.println(b.callM());
        Out.println(s.callM());
        Out.println(s.callOwn());
        Out.println(m.callM());
        Out.println(m.callOwn());
    }
}

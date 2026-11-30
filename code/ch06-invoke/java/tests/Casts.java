// checkcast and instanceof: classes, interfaces and arrays (JVMS 6.5).
public class Casts {
    // One bit per test, so that each object prints one number.
    static int kinds(Object o) {
        int k = 0;
        if (o instanceof Animal) k |= 1;
        if (o instanceof Dog) k |= 2;
        if (o instanceof Shape) k |= 4;
        if (o instanceof Named) k |= 8;
        if (o instanceof Object[]) k |= 16;
        if (o instanceof Animal[]) k |= 32;
        if (o instanceof Dog[]) k |= 64;
        if (o instanceof Shape[]) k |= 128;
        if (o instanceof int[]) k |= 256;
        if (o instanceof Object[][]) k |= 512;
        if (o instanceof Shape[][]) k |= 1024;
        return k;
    }

    public static void main(String[] args) {
        Object[] things = {
            new Dog(), new Puppy(), new Cat(), new Sq(1), new Tri(1),
            new Dog[1], new Puppy[2], new Animal[0], new Sq[1],
            new int[3], new Named[2][2], new int[1][1], null,
        };
        for (int i = 0; i < things.length; i++) {
            Out.println(kinds(things[i]));
        }
        Object o = new Puppy[1][1];
        Animal[][] aa = (Animal[][]) o;
        Object[] oo = (Object[]) o;
        Out.println(aa.length + oo.length);
        Shape s = (Shape) (Object) new Sq(4);
        Out.println(s.area());
        Dog d = (Dog) null;
        Out.println(d == null);
    }
}

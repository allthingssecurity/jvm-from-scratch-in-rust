// JVMS 5.5 step 3: a class whose initializer is running, asked for again
// by the same thread, counts as initialized. Parent's initializer reads
// Child.x while Child (whose initialization started first) waits for
// Parent: it sees 0, not 5.
public class InitCycle {
    public static void main(String[] args) {
        Out.println(Child.x);
        Out.println(Parent.seen);
    }
}

class Parent {
    static int seen = Child.x;
}

class Child extends Parent {
    static int x = 5;
}

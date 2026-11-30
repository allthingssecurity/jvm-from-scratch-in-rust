// Static fields and static initializers: what runs, and in what order.
public class Statics {
    static int counter;
    static long big = 1L << 40;
    static final int ANSWER = 42;       // a ConstantValue attribute
    static int[] table = new int[5];

    static {
        Out.println(1);                 // Statics is initialized before main
        for (int i = 0; i < table.length; i++) {
            table[i] = i * i;
        }
    }

    static int next() {
        return ++counter;
    }

    public static void main(String[] args) {
        Out.println(2);
        next();
        next();
        Out.println(next());
        Out.println(big + ANSWER);
        Out.println(table[4]);
        Out.println(3);
        Out.println(Child.value);       // Parent's initializer runs first
        Out.println(Child.value);       // ... and only once
        Out.println(7);                 // Lazy is not initialized yet
        Lazy.use();
        Out.println(Lazy.touched);
    }
}

class Parent {
    static int base;

    static {
        Out.println(4);
        base = 100;
    }
}

class Child extends Parent {
    static int value;

    static {
        Out.println(5);
        value = base + 1;
    }
}

class Lazy {
    static boolean touched;

    static {
        Out.println(6);
    }

    static void use() {
        touched = true;
    }
}

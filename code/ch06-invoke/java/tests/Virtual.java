// Virtual calls: overriding, super.m(), private methods and nestmates.
public class Virtual {
    private int secret = 42;

    private int peek() {
        return secret;
    }

    // A nested class is a nestmate: it may call peek(), and peek() may
    // call its private methods.
    static class Spy {
        int reach(Virtual v) {
            return v.peek() + 1;
        }

        private int hidden() {
            return 7;
        }
    }

    public static void main(String[] args) {
        Animal[] zoo = {new Dog(), new Cat(), new Puppy(), new Bird()};
        for (int i = 0; i < zoo.length; i++) {
            Animal a = zoo[i];
            Out.println(a.sound());
            Out.println(a.legs());
        }
        Puppy p = new Puppy();
        Out.println(p.describe());
        Out.println(p.tag());
        Virtual v = new Virtual();
        Out.println(v.peek());
        Spy s = new Spy();
        Out.println(s.reach(v));
        Out.println(s.hidden());
        Out.println(Animal.count);
    }
}

class Animal {
    static int count;

    Animal() {
        count++;
    }

    char sound() {
        return '?';
    }

    int legs() {
        return 4;
    }

    int describe() {
        return legs();
    }
}

class Dog extends Animal {
    char sound() {
        return 'W';
    }

    int describe() {
        return 10 * super.describe() + bark();
    }

    // Private: Puppy's bark() does not override it.
    private int bark() {
        return 1;
    }

    final int tag() {
        return bark() + 2;
    }
}

class Puppy extends Dog {
    int describe() {
        return 100 * super.describe() + bark();
    }

    private int bark() {
        return 9;
    }
}

class Cat extends Animal {
    char sound() {
        return 'M';
    }
}

class Bird extends Animal {
    char sound() {
        return 'T';
    }

    int legs() {
        return 2;
    }
}

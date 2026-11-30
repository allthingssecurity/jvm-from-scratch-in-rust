// A virtual call on null.
public class NullCall {
    public static void main(String[] args) {
        Animal[] zoo = new Animal[2];
        zoo[0] = new Cat();
        for (int i = 0; i < zoo.length; i++) {
            Out.println(zoo[i].sound());
        }
    }
}

// A cast that fails.
public class CastFail {
    public static void main(String[] args) {
        Object o = new Cat();
        Out.println(((Animal) o).legs());
        Dog d = (Dog) o;
        Out.println(d.legs());
    }
}

// What cortado and HotSpot answer differently after chapter 10.
public class Differences {
    public static void main(String[] args) {
        System.out.println(System.getProperty("java.vm.name"));
        System.out.println(Differences.class.getClassLoader());
        System.out.println(Differences.class.getModule());
        System.out.println(Runtime.getRuntime().maxMemory() >> 20);
    }
}

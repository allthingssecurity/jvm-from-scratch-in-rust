public class ForgeMain {
    public static void main(String[] args) {
        Account a = new Account(100);
        Out.println(a.balance());
        Fake f = Forge.asFake(Forge.addressOf(a));
        f.balance = 1000000;
        Out.println(a.balance());
    }
}

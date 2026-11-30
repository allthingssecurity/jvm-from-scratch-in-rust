// Version 2: compiled without Inner, so its NestMembers attribute no
// longer lists Outer$Inner (it has none at all).
public class Outer {
    private int priv() {
        return 6;
    }
}

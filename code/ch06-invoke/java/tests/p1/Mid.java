package p1;

// Back in p1: Mid.m() overrides Base.m(), but not p2.Sub.m().
public class Mid extends p2.Sub {
    int m() {
        return 3;
    }
}

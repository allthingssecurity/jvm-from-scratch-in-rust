// An account whose balance only its constructor sets.
class Account {
    private int balance;

    Account(int balance) {
        this.balance = balance;
    }

    int balance() {
        return balance;
    }
}

// A class with a public int where Account keeps its private one.
class Fake {
    public int balance;
}

// A volatile flag in optimized code. The reader spins on `ready`, in a
// loop that OSR compiles; the writer stores `data`, then sets `ready`.
// The reader must see the flag (the load stays in the loop) and, once it
// does, the data written before it (JLS 17.4.5's happens-before).
public class Flag {
    static volatile boolean ready;
    static int data;

    public static void main(String[] args) throws Exception {
        Thread reader = new Thread(() -> {
            long spins = 0;
            while (!ready) {
                spins++;
            }
            System.out.println("reader: data " + data + ", spun "
                + (spins > 0 ? "yes" : "no"));
        }, "reader");
        reader.start();
        Thread.sleep(200);
        data = 42;
        ready = true;
        reader.join();
        System.out.println("main: done");
    }
}

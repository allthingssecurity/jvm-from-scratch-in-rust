import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import sun.misc.Signal;

// kill -HUP to a waiting program: the VM's signal handler notes the
// signal, the Signal Dispatcher thread hands it to Java, and the Java
// handler runs on a thread of its own. A shutdown hook runs at the end.
public class Hup {
    public static void main(String[] args) throws Exception {
        CountDownLatch got = new CountDownLatch(1);
        Signal.handle(new Signal("HUP"), s -> {
            System.out.println("SIG" + s.getName() + " handled in \""
                + Thread.currentThread().getName() + "\"");
            got.countDown();
        });
        Runtime.getRuntime().addShutdownHook(new Thread(() ->
            System.out.println("shutdown hook ran")));
        System.out.println("waiting");
        System.out.println("signal arrived: "
            + got.await(5, TimeUnit.SECONDS));
    }
}

// Stays alive for a few seconds, so jcmd can list the VM's threads.
public class Sleep {
    public static void main(String[] args) throws InterruptedException {
        Thread.sleep(3000);
    }
}

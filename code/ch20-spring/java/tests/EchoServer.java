import java.net.InetSocketAddress;
import java.nio.ByteBuffer;
import java.nio.channels.ServerSocketChannel;
import java.nio.channels.SocketChannel;

/**
 * A blocking echo server on one thread: accepts args[1] connections on
 * port args[0], one after another, and sends each line back upper case.
 */
public class EchoServer {
    public static void main(String[] args) throws Exception {
        int port = Integer.parseInt(args[0]);
        int count = Integer.parseInt(args[1]);
        try (ServerSocketChannel ss = ServerSocketChannel.open()) {
            ss.bind(new InetSocketAddress("127.0.0.1", port));
            InetSocketAddress local = (InetSocketAddress) ss.getLocalAddress();
            System.out.println("listening on " + local.getAddress()
                + ":" + local.getPort());
            for (int i = 0; i < count; i++) {
                try (SocketChannel c = ss.accept()) {
                    ByteBuffer b = ByteBuffer.allocate(256);
                    int n = c.read(b);
                    String s = new String(b.array(), 0, n);
                    System.out.println("got " + n + " bytes from "
                        + ((InetSocketAddress) c.getRemoteAddress())
                            .getAddress());
                    c.write(ByteBuffer.wrap(s.toUpperCase().getBytes()));
                }
            }
        }
        System.out.println("done");
    }
}

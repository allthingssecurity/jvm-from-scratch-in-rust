import java.net.InetSocketAddress;
import java.nio.ByteBuffer;
import java.nio.channels.SelectionKey;
import java.nio.channels.Selector;
import java.nio.channels.ServerSocketChannel;
import java.nio.channels.SocketChannel;

/**
 * The same echo with a Selector (epoll) and non-blocking channels, the
 * way Tomcat's NIO connector works, on one thread.
 */
public class SelectEcho {
    public static void main(String[] args) throws Exception {
        int port = Integer.parseInt(args[0]);
        int count = Integer.parseInt(args[1]);
        Selector sel = Selector.open();
        System.out.println(sel.getClass().getName());
        ServerSocketChannel ss = ServerSocketChannel.open();
        ss.bind(new InetSocketAddress("127.0.0.1", port));
        ss.configureBlocking(false);
        ss.register(sel, SelectionKey.OP_ACCEPT);
        System.out.println("listening");
        int served = 0;
        while (served < count) {
            sel.select();
            for (var it = sel.selectedKeys().iterator(); it.hasNext(); ) {
                SelectionKey k = it.next();
                it.remove();
                if (k.isAcceptable()) {
                    SocketChannel c = ss.accept();
                    c.configureBlocking(false);
                    c.register(sel, SelectionKey.OP_READ);
                } else if (k.isReadable()) {
                    SocketChannel c = (SocketChannel) k.channel();
                    ByteBuffer b = ByteBuffer.allocate(256);
                    int n = c.read(b);
                    if (n > 0) {
                        b.flip();
                        String s = new String(b.array(), 0, n);
                        c.write(ByteBuffer.wrap(s.toUpperCase().getBytes()));
                    }
                    c.close();
                    served++;
                }
            }
        }
        sel.wakeup();
        sel.selectNow();
        sel.close();
        ss.close();
        System.out.println("served " + served);
    }
}

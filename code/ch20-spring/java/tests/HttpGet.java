import java.io.InputStream;
import java.io.OutputStream;
import java.net.Socket;

/** A client: GET a path from 127.0.0.1:port with java.net.Socket. */
public class HttpGet {
    public static void main(String[] args) throws Exception {
        try (Socket s = new Socket("127.0.0.1", Integer.parseInt(args[0]))) {
            s.setSoTimeout(5000);
            s.setTcpNoDelay(true);
            System.out.println("tcpNoDelay " + s.getTcpNoDelay());
            OutputStream out = s.getOutputStream();
            out.write(("GET " + args[1] + " HTTP/1.0\r\nHost: x\r\n\r\n")
                .getBytes());
            out.flush();
            InputStream in = s.getInputStream();
            byte[] all = in.readAllBytes();
            String r = new String(all);
            System.out.println(r.substring(0, r.indexOf("\r\n")));
            String body = r.substring(r.indexOf("\r\n\r\n") + 4);
            System.out.println("body: " + body.trim());
        }
    }
}

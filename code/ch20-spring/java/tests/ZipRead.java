import java.io.InputStream;
import java.util.Enumeration;
import java.util.jar.JarFile;
import java.util.zip.Adler32;
import java.util.zip.CRC32;
import java.util.zip.ZipEntry;
import java.util.zip.ZipInputStream;

/**
 * Reads every entry of a jar through ZipFile (RandomAccessFile and
 * Inflater) and again through ZipInputStream, and checksums them.
 */
public class ZipRead {
    public static void main(String[] args) throws Exception {
        long bytes = 0, xor = 0;
        int n = 0;
        try (JarFile jar = new JarFile(args[0])) {
            System.out.println("Main-Class: " + jar.getManifest()
                .getMainAttributes().getValue("Main-Class"));
            Enumeration<? extends ZipEntry> es = jar.entries();
            byte[] buf = new byte[8192];
            while (es.hasMoreElements()) {
                ZipEntry e = es.nextElement();
                CRC32 c = new CRC32();
                try (InputStream in = jar.getInputStream(e)) {
                    for (int k; (k = in.read(buf)) > 0; ) {
                        c.update(buf, 0, k);
                        bytes += k;
                    }
                }
                if (c.getValue() != e.getCrc()) {
                    System.out.println("CRC mismatch " + e.getName());
                }
                xor ^= c.getValue();
                n++;
            }
        }
        System.out.println("ZipFile: " + n + " entries, " + bytes
            + " bytes, crc xor " + Long.toHexString(xor));
        Adler32 a = new Adler32();
        int m = 0;
        try (ZipInputStream z = new ZipInputStream(
                new java.io.FileInputStream(args[0]))) {
            byte[] buf = new byte[1000];
            for (ZipEntry e; (e = z.getNextEntry()) != null; m++) {
                for (int k; (k = z.read(buf)) > 0; ) a.update(buf, 0, k);
            }
        }
        System.out.println("ZipInputStream: " + m + " entries, adler "
            + Long.toHexString(a.getValue()));
    }
}

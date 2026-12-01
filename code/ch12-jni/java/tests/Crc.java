import java.util.zip.CRC32;

// CRC32's natives are C in the JDK's libzip.so, and not in cortado:
// with -Xjni:jdk cortado opens libzip.so and calls them through JNI.
public class Crc {
    public static void main(String[] args) {
        byte[] data = new byte[1 << 20];
        for (int i = 0; i < data.length; i++) {
            data[i] = (byte) (i * 31);
        }
        CRC32 crc = new CRC32();
        long t0 = System.nanoTime();
        for (int i = 0; i < 10; i++) {
            crc.update(data, 0, data.length);
        }
        long us = (System.nanoTime() - t0) / 10_000;
        System.out.printf("crc32 %08x%n", crc.getValue());
        System.err.printf("%d us per MB%n", us);
    }
}

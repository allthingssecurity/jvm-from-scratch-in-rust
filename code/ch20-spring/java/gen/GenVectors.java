import java.io.ByteArrayOutputStream;
import java.nio.charset.StandardCharsets;
import java.util.jar.Attributes;
import java.util.jar.JarOutputStream;
import java.util.jar.Manifest;
import java.util.zip.*;

/**
 * Prints cortado/zip/src/vectors.rs: deflate streams, a jar file and
 * checksums made by the JDK's own zlib, for the zip crate's unit tests.
 * The plain data comes from text() and noise(), which the tests compute
 * the same way in Rust.
 */
public class GenVectors {
    static final String[] WORDS = ("the jar class loader inflate spring "
        + "tomcat java virtual machine heap thread native method bytecode "
        + "verifier stack frame object array string module boot zip entry "
        + "socket epoll buffer channel request lambda answer\n").split(" ");

    static long seed;
    static long next() {
        seed = seed * 6364136223846793005L + 1442695040888963407L;
        return seed;
    }
    /** Words from a list of 32, separated by spaces, n bytes. */
    static byte[] text(long s, int n) {
        seed = s;
        StringBuilder b = new StringBuilder();
        while (b.length() < n) {
            b.append(WORDS[(int) (next() >>> 59)]).append(' ');
        }
        return b.substring(0, n).getBytes(StandardCharsets.UTF_8);
    }
    /** Bytes that do not compress. */
    static byte[] noise(long s, int n) {
        seed = s;
        byte[] b = new byte[n];
        for (int i = 0; i < n; i++) b[i] = (byte) (next() >>> 56);
        return b;
    }

    static byte[] deflate(byte[] in, int level, int strategy,
                          boolean nowrap, byte[] dict) {
        Deflater d = new Deflater(level, nowrap);
        d.setStrategy(strategy);
        if (dict != null) d.setDictionary(dict);
        d.setInput(in);
        d.finish();
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        byte[] buf = new byte[4096];
        while (!d.finished()) out.write(buf, 0, d.deflate(buf));
        d.end();
        return out.toByteArray();
    }

    static String hex(byte[] b) {
        StringBuilder s = new StringBuilder();
        for (byte x : b) s.append(String.format("%02x", x));
        return s.toString();
    }

    static void bytes(String name, byte[] b) {
        String h = hex(b);
        System.out.println("pub const " + name + ": &str = concat!(");
        for (int i = 0; i < h.length(); i += 72) {
            System.out.println("    \"" + h.substring(i,
                Math.min(h.length(), i + 72)) + "\",");
        }
        if (h.isEmpty()) System.out.println("    \"\",");
        System.out.println(");");
    }

    static void num(String name, String type, long v) {
        System.out.println("pub const " + name + ": " + type + " = "
            + (type.equals("u32") ? String.format("0x%08x", v) : v) + ";");
    }

    /** A stream with what was compressed: seed and length, or a word. */
    static void stream(String name, String what, byte[] plain, int level,
                       int strategy, boolean nowrap) throws Exception {
        byte[] z = deflate(plain, level, strategy, nowrap, null);
        System.out.println("/// " + what + ", level " + level
            + ", strategy " + strategy + (nowrap ? ", raw" : ", zlib"));
        bytes(name, z);
        num(name + "_LEN", "usize", plain.length);
        CRC32 c = new CRC32();
        c.update(plain);
        num(name + "_CRC", "u32", c.getValue());
        Inflater inf = new Inflater(nowrap);
        inf.setInput(z);
        byte[] out = new byte[plain.length + 1];
        int n = inf.inflate(out);
        if (n != plain.length || !inf.finished()) throw new Error(name);
        num(name + "_ADLER", "u32", inf.getAdler() & 0xffffffffL);
    }

    /** What the JDK's Inflater says about a broken stream. */
    static void broken(String name, byte[] in, boolean nowrap) {
        Inflater inf = new Inflater(nowrap);
        inf.setInput(in);
        String msg;
        try {
            inf.inflate(new byte[1000]);
            msg = "no error";
        } catch (DataFormatException e) {
            msg = e.getMessage();
        }
        bytes(name, in);
        System.out.println("pub const " + name + "_MSG: &str = \"" + msg
            + "\";");
    }

    public static void main(String[] a) throws Exception {
        System.out.println("//! Made by the JDK's own zlib, Deflater and "
            + "JarOutputStream:");
        System.out.println("//! code/ch20-spring/vectors.sh, on "
            + System.getProperty("java.vm.name"));
        System.out.println("//! " + System.getProperty("java.version")
            + ". Do not edit.");
        byte[] hello = "hello, cortado\n".getBytes(StandardCharsets.UTF_8);
        stream("HELLO", "hello, cortado", hello, 6, 0, false);
        stream("EMPTY_RAW", "nothing", new byte[0], 6, 0, true);
        stream("EMPTY_ZLIB", "nothing", new byte[0], 6, 0, false);
        stream("TEXT_1", "text(1, 2000)", text(1, 2000), 1, 0, true);
        stream("TEXT_6", "text(1, 2000)", text(1, 2000), 6, 0, true);
        stream("TEXT_9", "text(1, 2000)", text(1, 2000), 9, 0, false);
        stream("TEXT_HUFF", "text(1, 2000)", text(1, 2000), 6,
            Deflater.HUFFMAN_ONLY, true);
        stream("TEXT_FILTERED", "text(1, 2000)", text(1, 2000), 6,
            Deflater.FILTERED, true);
        stream("BIG", "text(2, 40000)", text(2, 40000), 6, 0, true);
        stream("NOISE_0", "noise(3, 3000)", noise(3, 3000), 0, 0, true);
        stream("NOISE_6", "noise(3, 3000)", noise(3, 3000), 6, 0, false);
        byte[] run = new byte[70000];
        java.util.Arrays.fill(run, (byte) 'a');
        stream("RUN", "70000 times 'a'", run, 9, 0, true);
        // A preset dictionary (zlib's FDICT).
        byte[] dict = "the jar class loader ".getBytes(
            StandardCharsets.UTF_8);
        byte[] dz = deflate(text(4, 500), 6, 0, false, dict);
        System.out.println("/// text(4, 500), zlib, with DICT");
        bytes("DICT_STREAM", dz);
        System.out.println(
            "pub const DICT: &str = \"the jar class loader \";");
        num("DICT_ID", "u32", adler(dict));
        CRC32 dc = new CRC32();
        dc.update(text(4, 500));
        num("DICT_STREAM_CRC", "u32", dc.getValue());
        // Checksums.
        num("CRC_HELLO", "u32", crc(hello));
        num("ADLER_HELLO", "u32", adler(hello));
        num("CRC_BIG", "u32", crc(text(2, 40000)));
        num("ADLER_BIG", "u32", adler(text(2, 40000)));
        num("ADLER_NOISE", "u32", adler(noise(3, 3000)));
        // Broken streams.
        broken("BAD_TYPE", new byte[] {(byte) 0xff}, true);
        broken("BAD_HEADER", new byte[] {0x78, (byte) 0x9d, 0}, false);
        broken("TOO_FAR", new byte[] {3, 2, 0, 0}, true);
        byte[] h = deflate(hello, 6, 0, false, null);
        h[h.length - 1] ^= 1;
        broken("BAD_CHECK", h, false);
        broken("BAD_STORED", new byte[] {1, 5, 0, 5, 0}, true);
        // A jar: a manifest, a deflated text, a directory, a stored
        // entry, an empty entry.
        ByteArrayOutputStream jb = new ByteArrayOutputStream();
        Manifest m = new Manifest();
        m.getMainAttributes().put(Attributes.Name.MANIFEST_VERSION, "1.0");
        m.getMainAttributes().put(Attributes.Name.MAIN_CLASS, "demo.Hello");
        try (JarOutputStream j = new JarOutputStream(jb, m)) {
            j.putNextEntry(new ZipEntry("a/text.txt"));
            j.write(text(5, 3000));
            j.putNextEntry(new ZipEntry("dir/"));
            ZipEntry st = new ZipEntry("b/noise.bin");
            byte[] nz = noise(6, 500);
            st.setMethod(ZipEntry.STORED);
            st.setSize(nz.length);
            st.setCrc(crc(nz));
            j.putNextEntry(st);
            j.write(nz);
            j.putNextEntry(new ZipEntry("empty.txt"));
        }
        System.out.println("/// A jar: MANIFEST.MF, a/text.txt = text(5, "
            + "3000), dir/,");
        System.out.println("/// b/noise.bin = noise(6, 500) stored, "
            + "empty.txt");
        bytes("JAR", jb.toByteArray());
        try (ZipInputStream z = new ZipInputStream(
                new java.io.ByteArrayInputStream(jb.toByteArray()))) {
            StringBuilder names = new StringBuilder();
            for (ZipEntry e; (e = z.getNextEntry()) != null; ) {
                names.append(e.getName()).append(' ');
            }
            String all = names.toString().trim();
            int cut = all.indexOf(' ', 30);
            System.out.println("pub const JAR_NAMES: &str = concat!(");
            System.out.println("    \"" + all.substring(0, cut) + "\",");
            System.out.println("    \"" + all.substring(cut) + "\",");
            System.out.println(");");
        }
        byte[] mf = new byte[0];
        try (var ji = new java.util.jar.JarInputStream(
                new java.io.ByteArrayInputStream(jb.toByteArray()))) {
            ByteArrayOutputStream mo = new ByteArrayOutputStream();
            ji.getManifest().write(mo);
            mf = mo.toByteArray();
        }
        num("JAR_MANIFEST_CRC", "u32", crc(mf));
    }

    static long crc(byte[] b) {
        CRC32 c = new CRC32();
        c.update(b);
        return c.getValue();
    }
    static long adler(byte[] b) {
        Adler32 c = new Adler32();
        c.update(b);
        return c.getValue();
    }
}

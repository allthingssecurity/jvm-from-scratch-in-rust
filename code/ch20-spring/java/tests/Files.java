import java.nio.ByteBuffer;
import java.nio.channels.FileChannel;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.stream.Collectors;

/** java.nio.file and FileChannel on a directory given as argument. */
public class Files {
    public static void main(String[] args) throws Exception {
        Path dir = Path.of(args[0]);
        System.out.println("exists " + java.nio.file.Files.exists(dir)
            + ", directory " + java.nio.file.Files.isDirectory(dir));
        try (var s = java.nio.file.Files.list(dir)) {
            System.out.println("entries " + s.map(p -> p.getFileName()
                .toString()).sorted().collect(Collectors.joining(" ")));
        }
        Path f = dir.resolve("Files.java");
        System.out.println("size " + java.nio.file.Files.size(f));
        try (FileChannel ch = FileChannel.open(f, StandardOpenOption.READ)) {
            ByteBuffer b = ByteBuffer.allocateDirect(64);
            ch.position(7);
            int n = ch.read(b);
            b.flip();
            byte[] head = new byte[b.remaining()];
            b.get(head);
            System.out.println("read " + n + " at 7: "
                + new String(head).split("\n")[0]);
            System.out.println("channel size " + ch.size()
                + ", position " + ch.position());
        }
        byte[] all = java.nio.file.Files.readAllBytes(f);
        System.out.println("readAllBytes " + all.length);
        Path missing = dir.resolve("nope");
        try {
            java.nio.file.Files.size(missing);
        } catch (java.nio.file.NoSuchFileException e) {
            System.out.println("NoSuchFileException " + e.getFile()
                .endsWith("nope"));
        }
    }
}

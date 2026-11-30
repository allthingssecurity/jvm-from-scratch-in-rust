# War stories, chapter 3

## HotSpot runs a broken class file when the boot loader loads it

What happened: run.sh makes three broken copies of Hello.class (break.py): cut to 100 bytes, Methodref #1's
class index changed to 99 (the pool has 33 entries), and the Utf8 "Hello" replaced by the 4-byte standard UTF-8
form of U+1F600 plus "o". cjavap refuses all three with an offset; `java -cp` refuses all three with
ClassFormatError. Loaded through `-Xbootclasspath/a:` instead, HotSpot refuses only the truncated one: the
bad-index class runs and prints "Hello", and the bad-UTF-8 class gets as far as a NoClassDefFoundError for the
wrong name (`wrong name: ð...`, the first byte of the emoji decoded as Latin-1).

Evidence: results/raw/ch03-boot-micro.txt (also in ch03-run-*.txt). With
`-XX:+UnlockDiagnosticVMOptions -XX:+BytecodeVerificationLocal` the boot loader refuses the bad index too:
`ClassFormatError: Invalid constant pool index 99 in class file Hello`.

Cause (proved by the flag and the source): classFileParser.cpp at jdk-21+35 sets `_need_verify` from
`Verifier::should_verify_for(loader, ...)` (5515-5525), which for the boot loader is BytecodeVerificationLocal,
false by default. The cross-reference checks of the constant pool (`if (!_need_verify) break;`, 440-463) and
the UTF-8 check (`if (_need_verify) verify_legal_utf8(...)`, 320-330) are skipped. Hello.main never uses
Methodref #1 (only the constructor does), so nothing ever resolves the bad index. HotSpot trusts the classes
in its own image; cortado's parser checks every class it reads, java.base included, and chapter 3's diff shows
that costs no class of java.base its correctness.

## javap prints what it can

javap does not stop at the bad index: it prints the whole class with `???` where the name should be and an
`Error: invalid index #99` line (results seen on jvm2, `javap -v out/broken/badindex/Hello.class`). For the
bad UTF-8 it stops at once ("IO error reading ...: malformed input around byte 0"): its class file library
reads Utf8 entries with DataInputStream.readUTF. Three tools, three policies: javap shows as much as it can,
HotSpot refuses (for classes it does not trust), cortado refuses always and says where.

## The first PrintAssembly on the e2-micro printed only the OSR compile (chapter 2, tools.sh)

On jvm2 `-XX:-TieredCompilation -XX:CompileCommand=print,Hot::sum` printed both C2 compiles of Hot::sum; on the
e2-micro the program ended before C2 finished the normal compile, so only the OSR one (`Hot::sum @ 4`) was
printed and the script's grep failed. `-Xbatch` (compile in the foreground) made it deterministic on both.
Evidence: results/raw/ch02-tools-micro.txt before and after (the first version of the file was overwritten;
the failing run is described here only).

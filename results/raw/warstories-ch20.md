# War stories, chapter 20 (Spring Boot on cortado)

Collected on three branches: `spring-prep` (from ch13, jvm4), `spring-check` (ch15 + spring-prep, jvm1) and
`ch20-draft` (ch16 + spring-check, jvm3). Evidence: `springprep-*`, `springcheck-*` and `ch20-*` files in this
folder.

## From spring-prep (code/spring-prep-NOTES.md, section 7)

1. **The fat jar costs 2.4x in an interpreter.** HotSpot `-Xint`: 19.5 s to the first answer with `java -jar`,
   8.2 s exploded (`springprep-startup.txt`). Spring Boot 3.2+'s launcher reads nested jars in Java.
2. **One Selector made cortado run the JDK's own jimage reader.** `ServerSocketChannel.open()` looks up a
   service file through the system class loader, which asks every system module's reader, `ImageReader` over
   `NativeImageBuffer.getNativeMap`. Fix: a private mapping of lib/modules (`os::Mapping`).
3. **A lambda class got its nest host's index** (`StreamIter.java`; fixed in chapter 15's snapshot, a bug in
   chapter 11's `define_hidden`).
4. **Half of cortado's Spring start was collecting** on chapter 13's heap (990 full collections, 13.0 s of
   24.8 s); chapter 14's generations and growth policy took that away (`springcheck-cortado-trace.txt`: 49
   young collections in the whole run).
5. **"Have" is not "works".** The gap list said cortado had `Unsafe.objectFieldOffset0`; it was a stub. Same for
   `defineClass1` with a program's loader, `FileOutputStream` to files, and (found on ch20-draft)
   `Class.getProtectionDomain0`, which answered null.
6. **HotSpot hides natives behind intrinsics and tables** (`CRC32.updateBytes0` only with
   `-XX:-UseCRC32Intrinsics`; 145 natives arrive in `registerNatives` tables whether they run or not).
7. **Tomcat connects to itself to stop** (`unlockAccept`: `Net.connect0`, `pollConnect`, `NetworkInterface`).

## From spring-check

8. **One constant pool entry, two meanings.** The first request on a Tomcat executor thread hit
   `unreachable!("invokespecial resolves to a method")`: an invokespecial and an invokevirtual shared one cache
   slot. A chapter 6 bug; the fix went into chapter 16's snapshot (`SuperCall.java`).
9. **SIGTERM walked into three missing pieces in turn**: `NetworkInterface.getAll` (Tomcat's graceful
   shutdown), then `defineClass1` in Tomcat's web app loader (`JdbcLeakPrevention`; Tomcat catches the
   exception and goes on), then exit status 143 as on HotSpot.
10. **A safepoint took 157 ms to reach** (`springcheck-cortado-trace.txt`): a thread running Java code that
    Rust called (an initializer, `nesting` > 1) does not stop at polls (chapter 15's rule). Re-measured on
    ch20-draft (`ch20-trace-std2.txt`): median 1,048 ns, three over 10 ms, worst 178 ms; with -Xjit median
    0.2 ms, worst 95 ms (the larger median is not explained).

## Found on ch20-draft

11. **The log line that lost its path.** HotSpot's start log says `Starting HelloApp using Java 21.0.13.1 with
    PID ... (/home/user/.../BOOT-INF/classes started by user in ...)`; cortado's said `(started by user in ...)`
    (`springcheck-log-cortado-1.txt` against `springcheck-log-xint-1.txt`). Spring's `ApplicationHome` asks
    the main class for its `ProtectionDomain`'s `CodeSource`, and cortado's `getProtectionDomain0` returned
    null. The same stub stops the fat jar cold: `JarLauncher` finds its own jar through
    `Launcher.class.getProtectionDomain().getCodeSource()`. Now both print the path (`ch20-run-std2.txt`).
12. **The fat jar ran at the first try once loaders existed**: 49.3 s to the first answer interpreted, 19.9-20.2 s
    with the template JIT (HotSpot `-Xint` 17.4-17.5 s on jvm3; `ch20-measure-fat-std2.txt`). With the
    `getProtectionDomain0` stub put back, it stops in `JarLauncher` (`ch20-nopd-std2.txt`). Program-defined loaders needed one new idea: the resolution
    code that must call `loadClass` in Java has no thread's frames at hand, and runs it on a spare slot array.
13. **Where 333 MB went.** smaps: 16 MB of Java heap and 300 MB of malloc (`ch20-rss-before-std2.txt`); loading
    and linking the app's 5,459 classes with `-Xload`, no code run, costs 237 MB (`ch20-metadata-before-std2.txt`):
    about 40 KB per class where HotSpot keeps about 7.5 KB (NMT: Metaspace 32 MB, Symbol 14 MB, Class 5.6 MB for
    some 6,900 classes). Two cheap cuts: jars read on demand (20 MB), UTF-16 copies only when needed (25 MB plus
    half a million allocations): 337,464 KB to 280,280 KB (`ch20-rss-std2.txt`).
14. **malloc keeps nothing it does not use.** `malloc_trim(0)` through gdb on the running VM returned 600 KB of
    280,920 KB; malloc_stats said 202,672,592 of the main arena's 202,809,344 bytes were in use
    (`ch20-trim-std2.txt`). The memory is live metadata, not fragmentation.
15. **Spring's "Started" comes after the first answer.** The poller sees the first `curl` while `main` is still
    in `SpringApplication.run` (callRunners, events), so "first answer" is earlier than "process running for".
16. **Exploded flatters cortado.** HotSpot's application loader is Java code on the exploded class path too, while
    cortado's is Rust (chapter 8's shortcut). The fat jar removes the shortcut: cortado `-Xint` pays 3.4 times its
    exploded start, HotSpot `-Xint` 2.3 times (`ch20-measure-*-std2.txt`).
17. **pkill -f in a locked command kills the lock.** `pkill -f demo.HelloApp` inside `locked.sh` matched the
    remote shell's own command line and ended the ssh session (exit 255); `pkill -f "[d]emo.HelloApp"` does not.
    A lab note, not book material.

## Found when moving onto chapter 18's cortado

18. **The spare stack's rule, and the handshake that broke it.** `load_by_program` runs `loadClass` on a slot
    array the collector does not know, which is sound only if a thread inside Java code that Rust called
    (`nesting` > 1) never stops for a collection (chapter 15's rule; `poll`, `blocking` and `gc_allowed` all
    check it). Chapter 17 added `opt_handshake`, called from `initialize` (init.rs) after linking invalidated
    optimized code; it calls `stop_the_world`, whose first branch, when another thread is already collecting,
    called `block_safely` with no nesting check: the thread published itself as safe, and the collector would
    have rewritten its `t` (the spare stack, or the frames of an initializer) while Rust variables of the outer
    calls held stale references. Found by reading the code against the drafter's caveat, not by a crash: it needs
    `-Xjit:opt`, a class-hierarchy invalidation and a collection on another thread at the same moment. Fix:
    `safepoint.rs`, `stop_the_world` calls `Vm::blocking`, which is `block_safely` at nesting 1 and the
    "blocked, not safe" wait (the collection gives up) above it. Evidence: the code (`vm/src/safepoint.rs`,
    `vm/src/opt.rs` `opt_handshake`, `vm/src/init.rs`); the Spring runs with `-Xjit:opt` (`ch20-measure-*`,
    `ch20-trace-std2.txt`) and chapter 18's difftest (`ch20-earlier-std2.txt`) pass on the fixed code.

    Measured afterwards (`ch20-handshake-std2.txt`, `handshake.sh`): three runs of the app with `-Xjit:opt` under
    `-Xtrace:gc,safepoint` on the fixed cortado and three on a copy without the fix. In the final runs (jvm1,
    17:02 UTC) the fixed runs log 1, 10 and 8 `[safepoint] not reached: 1 thread(s) blocked in Java code that
    Rust called`, every unfixed run none: the path the fix closes is taken on every start, and before the fix
    that thread let a collection run while Rust held references the collector could not see. No run crashed,
    which is luck, not proof. (An earlier set of runs at 15:47 UTC logged exactly one per fixed run.)
19. **StackWalker did not see inlined frames.** `earlier.sh`, extended to run this chapter's programs with every
    method optimized (`FLAGS=-Xjit:opt,threshold=0,sync ./compare.sh`), found one difference: `Walk` printed
    `deep: 24` where HotSpot prints `deep: 44` (40 nested calls of `deep`, plus the frames below). The
    `StackWalker` natives of this chapter (`natives/stackwalk.rs`) walked `Thread::frames` directly; chapter 17's
    compiled frames stand for every method inlined into them, and its stack traces and `getCallerClass` see
    them through `Vm::expand` (HotSpot's vframes), but the walker, written on chapter 16's cortado, did not.
    Worse, a compiled frame's pc is a tagged site number, which the walker would have handed to Java as a bci.
    Fix: `callStackWalk` and `fetchStackFrames` walk `vm.expand(&t.frames)`. Evidence: the first run of
    `earlier.sh` on jvm1 (`ch20-walk-before-std2.txt`, below), and `ch20-earlier-std2.txt` after the fix.

        == the same, every method optimized
        ...
        DIFFERENT Walk: exit status 0 (HotSpot) and 0 (cortado)
        6c6
        < deep: 44
        ---
        > deep: 24
        ...
        same: 12, different: 1

# War stories, chapter 19 (draft branch ch19-draft, cortado of chapter 16)

The test-prep branch's stories (bugs 1 to 8, the heap harness, javac's stack map bug) are in
`code/test-prep-NOTES.md`, section 5, with their evidence in `results/raw/testprep-*.txt`. These are the ones
found while moving the tools onto chapter 16 and running them in the JIT modes.

## 1. The regression test failed on the first run (Unsafe field offsets)

test-prep's bug 1 (java.util.Random could not initialize: `Unsafe.objectFieldOffset(Field)` was a stub) was
fixed on that branch in `unsafe_.rs`. Chapter 15 had meanwhile fixed the same stub on the main line, for another
reason (Thread$ThreadNumbering asks for a field offset the same way), so the cherry-pick conflicted and I kept
chapter 15's version. The regression program that came with the fix, `java/regress/RandomSeed.java`, then failed
on its first run:

    DIFFERENT RandomSeed
    4d3
    < static field: java.lang.IllegalArgumentException

Chapter 15's natives returned the offset of a static field to `objectFieldOffset`. HotSpot's
`find_field_offset` checks that the field is static or not, as the call needs, and throws
IllegalArgumentException; test-prep's version did, chapter 15's did not. Fix: commit ea50c71
(`vm/src/natives/unsafe_.rs`: `reflected_field(vm, f, want_static)`; `staticFieldBase0` also links the class,
since the statics block is made at preparation). Evidence: `ch19-regress.txt`. Two fixes of one stub, and the
one with the test was the more careful.

## 2. A fuzzer that runs out of memory (chapter 15's `&'static` classes)

The verify target, run at chapter 16, restarted its worker every few seconds with "memory allocation of 67108864
bytes failed" (a new VM's 64 MB heap) under fuzz.sh's 2 GB `ulimit -v`. On test-prep (chapter 14) it ran 30
minutes without a restart. Chapter 15 made classes and methods `&'static` (`Box::leak` in `loader.rs`), which
took the reference counting out of every call (chapter 16 measured it), and a class is never freed: right for a
JVM that never unloads classes, wrong for a fuzzer that defines millions of mutated classes in one process. The
supervisor counted each of these as a crash ("abort (signal 6)"), with an input that "does not fail" when run
alone. Fix in cfuzz, not in the VM: a worker whose virtual size passes 1 GB exits with status 75 and the
supervisor starts a fresh one without calling it a crash ("fresh workers for memory" in the summary). The
supervisor now also saves the worker's last 4 KB of stderr next to each abort's input (`crashes/*.err`): that
is how the 64 MB message was seen at all, since the next worker overwrote `worker.err`.

## 3. `java)lang/String` (the verify fuzzer)

90 seconds into the first verify run at chapter 16:

    panic vm/src/verify.rs:95: index out of bounds: the len is 23 but the index is 23

The input differs from its seed in one byte of the constant pool: the `/` after `java` in the descriptor
`(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;` of an invokedynamic (a string concatenation) became
`)`. `(Ljava/lang/String;Ljava)lang/String;)Ljava/lang/String;` is a legal descriptor: JVMS 4.2.2 forbids only
`.`, `;`, `[` and `/` in an unqualified name, so `java)lang/String` is a class name. The parser (and test-prep's
bug 2 check) rightly accepted it; chapter 9's `split_method` cut the descriptor at the first `)` and walked the
"parameters" `Ljava` looking for a `;`. HotSpot verifies the method, tries to load `java)lang/String` for an
assignability check and throws `NoClassDefFoundError: java)lang/String`. The same first-`)` split was in chapter
13's `gc.rs arg_refs` (which slots of a native call hold references: a wrong answer there is a missed root) and
in chapter 12's long JNI names; grep found them once the fuzzer had shown the pattern. Fix: commit c8222a5,
`classfile::descriptor::split`, a parse that ends the parameters where the grammar does, used by all three.
Evidence: `ch19-paren-before.txt`. Story angle: test-prep's bug 2 was a descriptor the parser should have
refused; this one is a descriptor it was right to accept, and the bug was in code that "knew" the grammar.

## 4. NoClassDefFoundError: pkg.Gone, no cause (a regression program)

While checking that cortado's message for the class in story 3 matched HotSpot's (`java)lang/String` against
cortado's `java)lang.String`), I wrote `java/regress/MissingClass.java`: a class javac saw and the JVM cannot find
(`regress.sh` deletes `pkg/Gone.class`). HotSpot:

    pkg/Gone
    java.lang.ClassNotFoundException: pkg.Gone

cortado:

    pkg.Gone
    no cause

HotSpot names the class in its internal form, and when one of the JDK's Java class loaders looked for it (the
application loader here), the ClassNotFoundException that loader threw is the cause
(`SystemDictionary::handle_resolution_exception`); a class the boot loader cannot find gets no cause. cortado's
loader (chapter 8) has no Java class loader to throw anything and wrote the name with dots. None of chapters 4 to
16's programs, and none of cgen's, misses a class. Fix: commit 403ddd5: `Abort` carries an optional cause, made
without running its constructor so that no collection moves the exception while only Rust holds it;
`not_found(name, loader)` in `loader.rs`. Evidence: `ch19-regress.txt`.

## 5. A jtreg test that passed for the wrong reason (MultiThreadStackWalk)

The jtreg slice at chapter 16 (`ch19-jtreg.txt`) has 65 passes against chapter 14's 62 (`testprep-jtreg.txt`):
four tests that stopped on `Unsafe.park`, `Object.wait0` or a thread that "is not alive, but it should be" now
pass (NonOwnerOps, PhantomReferentClearing, IsAlive, StringRepeat, the last no longer a timeout: 26.0 s against
HotSpot -Xint's 7.4 s). And one test that passed at chapter 14 fails at chapter 16:
`test/jdk/java/lang/StackWalker/MultiThreadStackWalk.java`, with
`cortado: in thread 5: the native method boolean java.lang.StackStreamFactory.checkStackWalkModes() is not
implemented`. Before chapter 15, `Thread.start` did nothing: the test's threads never ran their stack walks, and
`main` found nothing wrong. With real threads they reach StackWalker's natives, which cortado does not have (the
same three StackWalker tests fail in `main`). A pass from a test whose work never happened.

## 6. System.exit(0) exits with status 1

Four of HotSpot's runtime/Thread tests (InterruptAtExit, IsInterruptedAtExit, SetNameAtExit, SetPriorityAtExit)
stopped at chapter 14 on `Unsafe.park`. At chapter 16 they run their whole body ("Executed 7911 loops in 30
seconds.") and then fail on `sun.nio.fs.UnixNativeDispatcher.init`. They end with `System.exit(0)` outside
jtreg. A two-line program shows it: `System.out.println("bye"); System.exit(0);` prints `bye`, then cortado stops
on the file system provider and exits with status 1. JDK 21's `Shutdown.exit` calls `logRuntimeExit`, which asks
`System.getLogger("java.lang.Runtime")` whether DEBUG is on (`javap -c -p java.lang.Shutdown`); the logging
configuration is read from a file, through the file system provider whose natives come in chapter 20. The JDK
catches any exception from the logger ("Runtime.exit logging failed"), but a missing native is not a Java
exception in cortado, it stops the VM (chapter 4's rule). None of chapters 4 to 16's programs and none of cgen's
calls `System.exit`. Not fixed here: it is chapter 20's natives.

## 7. The JIT modes found nothing (difftest at chapter 16)

The brief expected the JIT modes to find bugs. They did not: 500 programs of the final run (`ch19-difftest.txt`)
in `-Xint`, `-Xjit:threshold=0,sync`, `-Xjit:threshold=1,sync` and `-Xjit` all printed what HotSpot printed;
715 programs of an exploratory run before cgen's warm-up loop the same (`ch19-difftest-explore.txt`); the jtreg
slice gives the same verdicts and reasons with every method compiled (`ch19-jtreg-jit.txt`); the jit fuzz target
found no panic in the compiler. cgen had to learn to call helpers 250 times before `-Xjit` (threshold 200)
compiled any generated method at all (`ch19-warm-jit.txt`). The 11 stress-mode differences are all the
120-second limit, in the warm-up loop, every stopped run the same as HotSpot up to its last line; P50025 given
900 s matched in both stress modes (`ch19-difftest-p50025.txt`).

## 8. timeout's SIGTERM ends in the file system provider

The stopped stress runs end with `cortado: in thread 5: the native method int
sun.nio.fs.UnixNativeDispatcher.init() is not implemented`: SIGTERM is handled in Java (chapter 16), by
`Shutdown.exit` on a thread of its own, which meets story 6's gap. Evidence: the end of `ch19-difftest.txt`.

## 9. Havlak hung one run in ten under -Xjit:opt (chapter 14's full collection)

What happened: while chapter 18 was checked, Are We Fast Yet's Havlak under `-Xjit:opt` was still on its 14th
iteration after 13 minutes (a run takes about 90 s); the nine runs after it finished.
Evidence: `results/verify/ch18-awfy-jvmv-std.txt`, `results/verify/ch18-havlak-hang-jvmv-std.txt` (perf: 45.18% in
`vm::gc::full`; gdb: `gc::full` <- `Vm::opt_new_object`); commit 980ea62 on branch havlak-fix.
Cause: a full collection promoted the live young objects only if they fit above the old generation's `top`. The old
generation is never compacted, so a live object near -Xmx pins `top`; eden then stays full and every allocation runs
another full collection. Fix: count the free chunks too (`Heap::promotable`).
Repro: `java/regress/Pinned.java`. Chapter 18's cortado: 10,379 full collections, 55,168 to 55,592 ms; chapter 19's:
3 full collections, 303 to 316 ms; HotSpot -Xint Serial 174 to 179 ms (`results/raw/ch19-pinned.txt`). After the
fix, 15 of 15 Havlak runs under -Xjit:opt finished (`results/raw/ch19-havlak.txt`).

## 10. P50150 under opt0stress: a NullPointerException HotSpot does not throw (solved)

What happened: in the final difftest (jvm3, two programs at a time), P50150 under
`-Xjit:opt,threshold=0,sync -Xgc:stress` printed `b1 threw java.lang.NullPointerException` (and `b6 threw` the same)
where HotSpot and every other mode print the helper h0's lines and `b1 threw P50150$MyEx: BB`.
Evidence: `results/raw/ch19-difftest.txt` (prefix.sh: 105 of 140 lines, not the same), `results/raw/ch19-p50150.txt`.
Reruns: 3 alone, all right; 6 two at a time, one wrong (run 2b, the same diff, 3 NullPointerExceptions).

Narrowing: the first guess, an oop map of the optimizing JIT missing a register, was wrong. With register
allocation off, then inlining, then OSR, then the other passes one at a time, P50150 (8 copies at once) still
failed in 70 to 88% of runs (those runs' logs were not kept). Alone it nearly always passed: it needs a second
thread, and the only others are the JDK's (Reference Handler, Finalizer, Common-Cleaner).

Instrumented build (nesting printed when a thread is stopped for a collection): every failing run (15 of 24 for
P50150 cut to b0 and b1, 10 of 16 for NestedSafepoint) took one path once at nesting 2, no passing run did.
Cause: Vm::stop_the_world (vm/src/safepoint.rs), when another thread had already asked for a safepoint, called
block_safely, which publishes the thread as safe whatever its nesting. opt_handshake (opt.rs, from init.rs) calls
stop_the_world inside the Integer::sum bootstrap (nesting 2) when linking a class invalidated optimized code; a
JDK thread's collection then ran while link_call_site (invoke.rs) held the appendix array as a raw Ref, linked()
read the appendix from the array's old place (null), and Invokers$Holder.linkToTargetMethod called invokeBasic on
null at bci 4. Fix: blocking() instead of block_safely(), so a nested thread counts as blocked-not-safe and the
collection gives up (safepoint.rs's module comment). Found on branch p50150-fix (ecec21f), folded into tag ch19's
snapshot fixes; chapter 20 had made the same change for its own reason (loadClass on a spare stack).

Evidence (`results/raw/ch19-p50150-*.txt`): NestedSafepoint 56 runs 8 at a time, 33 wrong before (29 panics at
link.rs:610, 4 "has class word 0xffffffff"), 0 after; P50150 cut to b0/b1 (T1.java, on the branch only) 43 of 56
NPE before, 0 after; the original P50150, 0 of 8 right before, 8 of 8 after (4 at once on jvm3 and jvm4); cargo
test, regress.sh 20/20 and difftest 50000-50049 in the opt modes unchanged; tags ch19, ch20, ch21 rebuilt and
rerun (`ch19-p50150-tag-ch*.txt`): 56 of 56 each.

Still open, found on the way: a panic on a cortado thread other than main hangs the process instead of exiting
(p50150.sh uses timeout -s KILL).

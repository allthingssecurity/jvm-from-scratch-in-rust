# Chapter 19 prep: testing cortado (design note for the writer)

Branch `test-prep`, from tag `ch14`. Everything here was built and run on
`jvm4` (e2-standard-2, Ubuntu 24.04, rustc 1.97, OpenJDK 21.0.13). Raw
outputs are in `results/raw/testprep-*.txt` (made with record.sh). No
chapter text was written.

## 1. The tools

All in the workspace, no crates.io dependency (cfuzz has none at all):

| what | where | lines |
|---|---|---|
| `cfuzz`, the fuzzer (three targets, supervisor, minimizer, sampler) | `cortado/cfuzz/src/{main,engine,target,mutate,classmap,coverage,imagegen,rng}.rs` | about 1,600 |
| `cgen`, the Java program generator | `cortado/cfuzz/src/bin/cgen.rs` | about 1,800 |
| one hook in the VM for the verifier fuzzer | `Vm::define_and_link`, `cortado/vm/src/loader.rs` | 20 |
| scripts | `ch19-testing/*.sh`, `*.py`, `java/VerifyAll.java`, `java/regress/` | |

### 1.1 cfuzz

`cfuzz fuzz TARGET --seeds S... --seconds N --out DIR` runs a supervisor
process that starts `cfuzz worker` and reads one-line reports from it
(STAT once a second, CRASH on a new crash). The worker:

- loads the seeds (a directory, a file, `jrt:java.base` = every class of
  a module straight from lib/modules through the jimage crate,
  `jimage:index` = the real header and index plus 64 KB of resources,
  `jimage:small` = small images written by `imagegen.rs`, the same
  writer as the jimage crate's tests);
- loops: pick a corpus entry, mutate it, write it to `OUT/cur.bin` (one
  pwrite, so whatever kills the process, the input that did it is on
  disk), run the target inside `catch_unwind` with a panic hook that
  records place and message instead of printing;
- keeps an input when it reaches a new coverage edge or bucket, or gives
  a verdict of a new shape (the only feedback a build without coverage
  has);
- panics are deduplicated by signature (place + message, digits
  replaced by `#`) and saved in `OUT/crashes/`.

The supervisor restarts the worker when it dies (stack overflow, failed
allocation, abort: saved as `abort (signal N): last stderr line`) or
stops reporting for 15 s (a hang), and sums up: execs, execs/s,
restarts, corpus, edges, unique crashes.

**Coverage without a fuzzing library.** `ch19-testing/build.sh` builds
cfuzz a second time with

    RUSTFLAGS="-Cpasses=sancov-module
      -Cllvm-args=-sanitizer-coverage-level=3
      -Cllvm-args=-sanitizer-coverage-inline-8bit-counters
      -Coverflow-checks=on -Cdebug-assertions=on"
    cargo build --release -p cfuzz --bin cfuzz --target-dir target/cov \
      --target x86_64-unknown-linux-gnu

All stable flags; no nightly, no rustup. LLVM puts a one-byte counter on
every edge and calls `__sanitizer_cov_8bit_counters_init(start, stop)`
once per module before main; `coverage.rs` (cfuzz's one module that allows
`unsafe`: the `extern "C"` function and one block, with SAFETY comments)
defines that function, zeroes
the counters before each input and compares them with AFL's buckets
after. 44,949 edges in the instrumented binary (classfile, jimage, vm,
cjavap's printer, cfuzz). Three traps met on the way, worth a paragraph:
- without `--target`, RUSTFLAGS also reach build scripts (libc's), which
  then fail to link: undefined `__sanitizer_cov_8bit_counters_init`;
- the cgen binary in the same crate has no such function either: build
  `--bin cfuzz` only;
- I first symlinked `target/cov/release` to the target's release dir for
  a short path; with `--target`, `target/cov/release` is where cargo puts
  host artifacts, so the next build waited forever on its own lock
  ("Blocking waiting for file lock on build directory").

Overflow checks are on in the fuzz build, as cargo-fuzz does: an
arithmetic overflow that a debug build (and `cargo test`) would panic on
counts as a crash.

**Targets** (`target.rs`):
- `classfile`: `ClassFile::parse`, then every descriptor parsed, every
  Code array decoded, and cjavap's printer run on the result (cjavap's
  `print.rs`, `attrs.rs`, `out.rs`, `signature.rs` are compiled into
  cfuzz with `#[path]`). Mutations: AFL-style havoc (bit flips,
  interesting 8/16/32-bit values, small arithmetic, deleted, repeated,
  copied and spliced chunks, truncation), big-endian.
- `jimage`: `Image::from_bytes`, five fixed lookups, up to 4,096 entries'
  locations and names, `find` and `resource` on the first 64, then
  `entries()`. Havoc little-endian; half the changes go to the header and
  index (computed from the header).
- `verify`: a VM that has not booted (as for `-Xload`), class path = the
  seeds; each input goes through `Vm::define_and_link` (define with the
  application loader, link, which verifies; then the loader's table goes
  back to the class path's class of that name). Seven inputs in eight get
  structure-aware mutations (`classmap.rs` finds each method's code,
  max_stack/max_locals, handlers and StackMapTable in the raw bytes;
  `mutate::code` changes an opcode to one of the same length, a branch
  offset, a local or constant pool index, max_stack or max_locals, a
  handler field, a stack map byte, turns an instruction into nops or
  swaps two instructions; no length changes, so the file still parses),
  one in eight gets havoc. The VM is renewed after a panic and every
  1,000 classes.

`cfuzz min TARGET [--cp DIR] IN OUT`: delta debugging on bytes (remove
chunks, halving), then zero each byte; a candidate is kept when a child
`cfuzz run` fails with the same signature (so aborts minimize too). For
class files deletion almost never survives; the zeroing does the work (a
zero in code is a nop): the descriptor crash went from 1,580 bytes to
1,580 bytes with 73 set to zero.

`cfuzz run TARGET FILE...`: the verdict on each file (exit status 3 on a
panic). `cfuzz sample --seeds S --count N --out DIR`: N class files with
one to three code mutations, all in one method, and cortado's verdict on
each, for HotSpot to judge (verifycmp.sh).

### 1.2 cgen and the differential tester

`cgen FIRST COUNT DIR` writes `P<seed>.java`. Same seed, same program.
Each program: a sealed `Expr` hierarchy of records with a pattern switch
(record patterns, guards), an interface `Shape` with a default method,
`Base`/`A`/`B`/`C` with virtual methods whose bodies are generated, an
enum, a record `Pt`, `Init1`/`Init2` (static initializer order, with
output), `Bad` (initializer that throws: ExceptionInInitializerError,
then NoClassDefFoundError), deep recursion (to 2,500) and a caught
StackOverflowError, finally overriding return, two default methods
called with `X.super`, varargs, a Comparable class sorted by Arrays.sort,
an inner class reaching a private field and a private static method of
the outer class (nest mates), an AutoCloseable for try-with-resources
with suppressed exceptions; 2 to 6 generated helpers (each may call the
ones before it, loops of at most 3 turns) and 4 to 11 blocks of 4 to 13
statements, each block called from main inside `try/catch (Throwable)`
that prints the exception.

Expressions: int, long, double, boolean, String, typed, at most 4 deep;
overflow, `MIN_VALUE / -1`, shifts by any count, all casts, NaN and
signed zeros, `Math.*Exact`, Integer/Long/Double library calls,
StrictMath (fdlibm in Java since JDK 21, so the same bits on any JVM;
Math.sin and friends are left out, HotSpot may use other code for them),
String methods and concatenation (indy), String.format,
`Double.toString`/`Float.toString`, BigInteger, BigDecimal,
`java.util.Random(seed)`, TreeMap, HashMap lookups (never iterated),
ArrayList, Collections.sort/shuffle(Random), StringBuilder, boxing and
`==` on boxes, lambdas and an IntStream, arrays of every kind
(clone, arraycopy, sort, deepToString, ArrayStoreException,
NegativeArraySizeException), a null receiver (helpful NPE message),
stack traces (method name and line number), strings outside Latin-1
(printed escaped as `\uXXXX`, so the output does not depend on the
platform's encoding), labels, switches (dense, sparse, on strings with
`"Aa"`/`"BB"` hash collisions, switch expressions), loops with
break/continue. Every value is printed with a label, or folded into a
checksum inside loops; the checksum is printed at the end. No threads,
no clock, no identity hash codes.

`difftest.sh FIRST COUNT DIR [EVERY]`: `gen.sh` (cgen + javac -g, 250
files a batch; `SKIPGEN=1` reuses DIR), then each program on HotSpot (`-Xint
-XX:+UseSerialGC -Xmx64m`) and cortado, and every EVERY-th one on
cortado `-Xgc:stress` too, two at a time; stdout + stderr + exit status
compared byte for byte. `minimize.py SRC OUT` shrinks a diverging
program by ddmin on lines (javac as the validity oracle); I did not need
it: no divergence survived (section 3).

### 1.3 Verifier comparison

`verifycmp.sh CLASSES COUNT DIR [R=...]`: `cfuzz sample` writes COUNT
mutants (seed 19) and cortado's verdicts; `java/VerifyAll.java` gives
HotSpot's (`-XX:+UnlockDiagnosticVMOptions
-XX:+BytecodeVerificationRemote`, fresh child-first loader per mutant,
`getDeclaredMethods()` to force linking: jvm.cpp
get_class_declared_methods_helper links first); `verdicts.py` compares
verdict, headline, and the `Location` and `Reason` lines.

### 1.4 jtreg slice

`jtreg.py JDK_TESTS OUT DIR...`: the sparse checkout of jdk-21+35
(`git clone --depth 1 --branch jdk-21+35 --filter=blob:none --sparse
https://github.com/openjdk/jdk.git`, then `git sparse-checkout set
test/jdk/java/lang test/hotspot/jtreg/runtime
test/hotspot/jtreg/compiler/c1 test/hotspot/jtreg/compiler/codegen`).
A test qualifies when its header has one `@test`, one `@run main ...`
(or `main/othervm` with only `-X`/`-XX` flags), no `@library`,
`@modules`, `@build`, `@compile`, `@requires`, `@key`, no package. The
harness itself is not used: javac, then each JVM, pass = exit status 0.
`-Xmx`/`-Xms` from the test go to both JVMs (else `-Xmx512m`); other
flags (JIT, logging, `-Xss`) are HotSpot's and are dropped.

### 1.5 How to run (on the VM)

    code/lab/push.sh VM cortado ch19-testing ch03-classfile ch10-boot \
      ch11-indy ch12-jni ch13-gc ch14-gengc
    cd code/ch19-testing
    ./build.sh                      # both builds, cargo test
    ./seeds.sh $HOME/seeds          # 936 class files
    ./fuzz.sh classfile 1800 /tmp/f-classfile $HOME/seeds/cls  # one
    nohup ./fuzzall.sh 1800 /tmp/final > /dev/null 2>&1 &    # all three
    # fuzz.sh: 2 GB ulimit -v, then minimizes every crash it found
    ./verifycmp.sh $HOME/seeds/cls 2000 /tmp/vc
    ./difftest.sh 10000 3000 $HOME/diff 10
    ./regress.sh
    python3 -I jtreg.py $HOME/jdk21-tests $HOME/jt test/jdk/java/lang \
      test/hotspot/jtreg/runtime test/hotspot/jtreg/compiler/c1 \
      test/hotspot/jtreg/compiler/codegen

## 2. Numbers

All on jvm4, an e2-standard-2 (2 vCPUs, one physical core shared with
other tenants: execs/s move by tens of percent from run to run).

### 2.1 Fuzzing

Final runs, 30 minutes each, one at a time, nothing else on the VM,
coverage build, seeds as in fuzz.sh, all bug fixes in
(`testprep-fuzz-{classfile,jimage,verify}.txt`):

| target | execs | execs/s | corpus | edges reached (of 44,949) | crashes |
|---|---|---|---|---|---|
| classfile (+ cjavap's printer) | 8,171,386 | 4,535 | 9,473 | 3,188 | 0 |
| jimage | 1,275,401 | 709 | 217 | 368 | 0 |
| verify | 10,000,616 | 5,558 | 200,000 (the cap) | 5,221 | 0 |

No worker restarts (no stack overflow, failed allocation or hang) in any
of the three. With bugs 1 to 8 fixed, 19.4 million inputs found nothing.
The verify target hit the corpus cap: its verdict feedback keeps every
new verdict shape, and a VerifyError's Location and Reason name classes
and methods, so 225,446 shapes; most of those inputs add nothing.
Feeding back only the headline would keep the corpus useful; not done.

Round 1 (10 minutes each, chapter 14's code, the machine shared with the
jtreg run): classfile 1,439,802 execs (2,403/s), 0 crashes; jimage
233,481 execs (390/s), 0 crashes; verify 1,701,480 execs (2,840/s),
corpus 40,437, 5,004 edges, **1 crash: bug 2** (minimized: 73 of its
1,580 bytes set to zero). Not saved with record.sh (they ran under
nohup); the verify run's summary lines are quoted in
`testprep-bug2-descriptor.txt`. Smoke runs during development (30 s)
gave classfile 3,763 execs/s with coverage and 9,638 without: the
counters cost 2.6x on that target.

### 2.2 Differential testing

Final run (`testprep-difftest.txt`): seeds 10000 to 12999, the cgen of
the branch head (the later line wrapping of cgen.rs produces identical
programs: checked on 200 seeds), javac refused 0 of 3,000, each program
on HotSpot `-Xint -XX:+UseSerialGC -Xmx64m` and cortado, every 50th also
on cortado `-Xgc:stress`, two at a time:

| | programs |
|---|---|
| run | 3,000 in 2,183 s |
| same output under -Xint | 2,999 |
| different | 1: P12335, **javac's bug, not cortado's** (5.6) |
| run under -Xgc:stress | 60 |
| same under -Xgc:stress | 59 |
| different under -Xgc:stress | 1: P11450, killed by the 120 s timeout; given 900 s it ran 260 s and printed the same 3,012 lines as HotSpot (`testprep-difftest-p11450.txt`) |

So: no cortado bug in 3,000 programs of the final generator, 2,999
identical outputs. The stress mode is slow on these programs
(allocation-heavy: BigInteger, String.format; P11450 needed 260 s), which
is why only one in fifty ran under it (with one in ten, the first try
was on course for several hours and I stopped it). In all, counting the
runs during development, 4,960 generated programs ran on both JVMs.

Before the final run, during development: 100 + 1,000 + 200 programs of
earlier cgen versions, all the same; 300 programs of the version with
java.util.Random: 269 stopped by bug 1; after the fix, 299 of 300 the
same and the one left was the heap story (5.4).

### 2.3 Verifier against HotSpot

`testprep-verifycmp-after.txt` (branch head) and
`testprep-verifycmp-before.txt` (chapter 14's verify.rs, same harness),
2,000 mutants from the 936 seed classes, seed 19:

| | ch14 | branch head |
|---|---|---|
| same verdict, same headline, Location and Reason | 1,457 | 1,783 |
| both accept | 198 | 198 |
| same error, other message | 283 | 18 |
| same headline, other details | 54 | 0 |
| different verdict | 8 | 1 |

So 1,981 of 2,000 (99.05%) now agree in verdict and message, against
1,655 (82.75%) at chapter 14. Of the 19 left, 17 are ClassFormatErrors
from cortado's class parser, with the parser's own message where
HotSpot's verifier has another (4), and 2 are a goto_w far past the
code (4). Verdicts (accept or which error) now differ for one file in
2,000.

### 2.4 jtreg slice

From 3,117 test files in the four folders: 108 qualify (skipped: 658
without `@test` (helpers, data), 556 in a package, 491 `@requires`, 370
`@library`, 251 with no `@run` main, 208 `@modules`, 133 `@compile`, 71
testng, 59+28+23+1 with several `@run`, 58 `@build`, 52 `@key`, 13
junit, 12 preview, a few with `-D`/`-ea` options).
(`testprep-jtreg.txt`: the per-test table follows the summary; columns:
verdict, test, HotSpot time or status, cortado time or status, reason.)

| verdict | tests |
|---|---|
| pass on both | 62 |
| fails on cortado, passes on HotSpot | 45 |
| fails on HotSpot too (needs jtreg's resources) | 1 |

What passes: 13 of HotSpot's Nestmates tests (private fields, methods,
constructors, statics through invoke, reflection and method handles),
6 lambda-features tests (interface initialization order, invokespecial
on interfaces), String (indent, isBlank, lines, repeat, strip,
transform), StringConcatFactory/BasicTest, Math/RoundTests,
reflect/Proxy/Boxing, ref/EnqueuePollRace and ReferenceEnqueue,
StackWalker/DumpStackTest, the verifier's TestStaticIF and
DefaultMethodRegressionTests, CheckUnhandledOops/TestOutOfMemory,
StringIntrinsic/StringIndexOfChar, clone/AbstractClone, and more.

Why the 45 fail:

| reason | tests |
|---|---|
| `sun.nio.fs.UnixNativeDispatcher.init` (the file system provider; java.lang.management and others reach it) | 21 |
| `Unsafe.park`, `Object.wait0`, `Thread.getThreads`, a thread that should be alive (chapter 15) | 9 |
| `ProcessImpl.init`, `ProcessHandleImpl.initNative` (no processes) | 6 |
| `StackStreamFactory.checkStackWalkModes` (StackWalker's natives) | 3 |
| a class loader of the program's own | 2 |
| `java.lang.reflect.Array.get`, `Array.multiNewArray` (message says chapter 12) | 2 |
| timeout at 60 s (StringRepeat: 13.9 s on HotSpot -Xint and 50.7 s on cortado in a first run with the default heaps; ReflectOutOfMemoryError) | 2 |

None of the 45 is a wrong answer: each stops on something cortado does
not have, with cortado's own message. No test passed on cortado and
failed on HotSpot.

### 2.5 Results files (`results/raw/`, all made with record.sh)

| file | what |
|---|---|
| `testprep-build.txt`, `testprep-tests.txt` | build.sh (both builds) and `cargo test` at the branch head |
| `testprep-fuzz-{classfile,jimage,verify}.txt` | the final 30-minute runs |
| `testprep-difftest.txt`, `testprep-difftest-p11450.txt` | the final 3,000 programs; the stress timeout rerun |
| `testprep-verifycmp-{before,after,harness}.txt` | the verifier comparison: chapter 14, branch head, the first (wrong) harness |
| `testprep-jtreg.txt`, `testprep-jtreg-firstrun.txt` | the jtreg slice (final; first run with default heaps) |
| `testprep-bug1-random-{before,after}.txt` | bug 1 |
| `testprep-bug2-descriptor.txt` | bug 2 |
| `testprep-harness-heap.txt` | the heap-size divergence (5.4) |
| `testprep-javac-stackmap.txt` | the javac bug (5.6) |
| `testprep-regress.txt` | regress.sh, fmt, clippy, java.base under -Xverify:all |

## 3. Bugs found and fixed

Eight fixes, each with a regression test: two bugs that stopped or
crashed cortado (1, 2) and six places where its verifier disagreed with
HotSpot's, in verdict or message (3 to 8). Names of functions are as at
the branch head.

| # | found by | chapter whose code it was | fix | regression test |
|---|---|---|---|---|
| 1 | differential tester | 10 (`natives/unsafe_.rs`; the stub said "chapter 12", which never filled it) | `objectFieldOffset0`, `staticFieldOffset0`, `staticFieldBase0` for a `java.lang.reflect.Field`, and `field_offset()`: `vm/src/natives/unsafe_.rs` (commit 356ddf3) | `ch19-testing/java/regress/RandomSeed.java`, run by `ch19-testing/regress.sh` |
| 2 | verify fuzzer | 3 (`classfile/src/constant.rs`) | `ConstantPool::check_descriptor()`, called from `check_references()`: the descriptor of every Fieldref, Methodref, InterfaceMethodref, MethodType, Dynamic, InvokeDynamic is checked against JVMS 4.3 (commit 58ae644) | `classfile/src/tests.rs`, `a_member_reference_needs_a_good_descriptor` |
| 3 | verifier comparison | 9 (`vm/src/verify.rs`) | HotSpot's own bytecodes 0xcb to 0xee: `INTERNAL`, `internal_name()`, `internal_instruction()`, the check before `step()` in `verify_method`, the location's opcode name in `report()` (commit cce07a3) | `vm/src/tests.rs`, `the_verifier_says_what_hotspot_says` (cases 2, 3) |
| 4 | verifier comparison | 9 | `pop2()`: HotSpot's pop_stack_2 runs both pops and the second failure's message wins; `pop_each()` for arguments, field values and long/double returns, where HotSpot pops slot by slot and stops at the first failure (commits cce07a3 and 455258a) | `the_verifier_says_what_hotspot_says` (case 1) |
| 5 | verifier comparison | 9 | `cp_check()`: "Illegal constant pool index N" for an index outside the pool (verify_cp_index), "Illegal type at constant pool entry N" only for a wrong kind (verify_cp_type) | `the_verifier_says_what_hotspot_says` (case 4) |
| 6 | verifier comparison | 9 | `format_checks()`, called first in `verify_class()`: what HotSpot's ClassFileParser checks before any method is verified: "Arguments can't fit into locals in class file X", LocalVariableTable/LocalVariableTypeTable "Invalid start_pc/length/index N in ... in class file X" (the long/double extra slot only in LVT, as in parse_localvariable_table) | `the_verifier_says_what_hotspot_says` (the ClassFormatError at the end) |
| 7 | verifier comparison | 9 | `stack_maps()`: "StackMapTable format error: bad type array size" and "bad offset for Uninitialized" are ClassFormatErrors naming the method (`format_error()`), as HotSpot's check_verification_type_array_size and parse_verification_type make them; a chop past the locals is the former | verifycmp.sh |
| 8 | verifier comparison | 9 | `bad_map()`: "StackMapTable error: bad offset" is reported at bci 0 (ErrorContext::bad_stackmap; commit 455258a) | verifycmp.sh |

Every fix keeps all of java.base loading and verifying (`cortado
-Xverify:all -Xload:` the 7,633 classes: 7,633 loaded, 7,633 linked) and
`cargo test` green (classfile 24 tests, jimage 5, vm 56, cjavap 2).

For the main line: commits 356ddf3 (bug 1) and 58ae644's
`classfile/src/constant.rs` + `classfile/src/tests.rs` part (bug 2) stand
alone; the verifier changes (3 to 8) touch only `vm/src/verify.rs` and
`vm/src/tests.rs`. `Vm::define_and_link` (loader.rs) is the only new
public API, used only by cfuzz.

## 4. What's left

- **The class parser's own messages.** 17 of the 19 verifier-comparison
  mutants that still differ (section 2.3) are ClassFormatErrors whose
  text is the classfile crate's ("at byte 2884: constant pool index 124
  is not a Class in class file") where HotSpot says "StackMapTable format
  error: bad class index", "access beyond the end of attribute",
  "Illegal exception table range in class file X". The cause is design:
  cortado parses StackMapTable and the exception table eagerly, for
  every class, in the parser; HotSpot reads the stack map lazily, in the
  verifier, only for classes it verifies (so a boot class with a broken
  StackMapTable loads fine on HotSpot and fails on cortado). Matching
  HotSpot means either a lazy StackMapTable in the classfile crate or a
  message table in vm/src/loader.rs's `parse()`; neither is done. One
  mutant (01957) differs in verdict for the same reason: HotSpot reaches
  a bad frame offset before the bad tag the parser refuses.
- **"Illegal target of jump or branch (bci 2 + offset 1376256)".** A
  goto_w far past the code: HotSpot's message comes from outside
  classfile/ and interpreter/ (not found in the sparse checkout);
  cortado says "Expecting a stackmap frame at branch target". Two cases.
- **Breakpoint (0xca).** HotSpot's code_or_bp_at looks it up as a JVMTI
  breakpoint; what HotSpot's verifier says about a class file holding a
  literal 0xca, and whether cortado says the same, was not tested.
- **jtreg failures** (section 2.4): all are features cortado does not
  have at chapter 14, not wrong answers: java.lang.Process
  (`ProcessImpl.init`, `ProcessHandleImpl.initNative`), the file system
  provider (`sun.nio.fs.UnixNativeDispatcher.init`, which every
  java.lang.management test and some others reach), StackWalker
  (`StackStreamFactory.checkStackWalkModes`), threads, park and
  `Object.wait0` (chapter 15), class loaders of the program's own,
  `Thread.getThreads`, and two reflection natives whose message names
  chapter 12 although chapter 12 is done (`Array.get`,
  `Array.multiNewArray`). Two timeouts at 60 s: `StringRepeat` (13.9 s on
  HotSpot -Xint, 50.7 s on cortado in the first run) and
  `ReflectOutOfMemoryError` (fills a 512 MB heap through reflection).
  Chapter 20 (NIO, jar files) will turn several of these into passes;
  rerun `jtreg.py` then.
- **Heap before stack.** In a first jtreg run with each JVM's default
  heap (`testprep-jtreg-firstrun.txt`), ReflectStackOverflow (recursive
  `Method.invoke`, expects StackOverflowError; its `-Xss512k` is
  HotSpot's and was dropped) ended on cortado with OutOfMemoryError in a
  64 MB heap: each reflective level allocates, and cortado's stack lets
  the recursion go deep enough to fill the heap first. With `-Xmx512m`
  it passes. StringCoding/Enormous needs its own `-Xmx200m`, which the
  first run dropped. Chapter 15 or 19 may want a `-Xss`.
- **A main class that fails to link.** HotSpot prints "Error: Unable to
  initialize main class X / Caused by: java.lang.VerifyError..."; cortado
  leaves that to LauncherHelper, whose message path reaches the file
  system provider, and stops on `UnixNativeDispatcher.init` instead
  (5.6). Chapter 20's natives, or cortado printing it itself as it does
  for "Could not find or load main class", would close it.
- **Stale chapter labels.** Missing natives under java.lang.reflect say
  "not implemented yet (chapter 12)" after chapter 12; the Unsafe stub
  fixed in bug 1 said the same. Worth a grep before the book ships.
- **Fuzzing depth.** The classfile and jimage targets found nothing in
  their runs. The jimage target is slow because an input that starts
  from the real index is a 1.5 MB buffer (30,812 entries) that
  `Image::from_bytes` copies and the target walks (up to 4,096 entries)
  for every execution. A target that maps the file, or an index cut to a
  few hundred entries, would be faster; not needed for the chapter.
- **cgen blind spots** (deliberate or not done): threads, the clock,
  identity hash codes and anything printed through them (Object.toString,
  HashMap iteration over objects), Math.sin/cos/tan/exp/log/pow (HotSpot
  may use intrinsic stubs that differ from fdlibm in the last bit, which
  the JLS allows), floating-point output through `String.format("%a")`,
  interfaces with generic bridge methods beyond Comparable, inner class
  chains, exceptions from static initializers of interfaces, very deep
  recursion (StackOverflowError depth differs between JVMs, so only "it
  was thrown" is printed).

## 5. War stories

Each with its evidence file in `results/raw/`.

### 5.1 Three hundred programs, one stack trace (bug 1)

The first 1,300 generated programs ran the same on both JVMs. Then cgen
learned `new java.util.Random(seed)` (and BigInteger, StrictMath,
TreeMap...), and of the next 300 programs, 269 stopped on cortado with

    cortado: Unsafe on a java.lang.reflect.Field is not implemented yet (chapter 12)
        at jdk.internal.misc.Unsafe.objectFieldOffset(pc 14)
        at java.util.Random.<clinit>(pc 81)

java.util.Random's static initializer asks
`Unsafe.objectFieldOffset(Random.class.getDeclaredField("seed"))`, for
deserialization. Chapter 10 left the three Field-based natives as a stub
that named chapter 12; chapter 12 added reflection but not those. One
missing native, reached from the most ordinary class in java.util, and
none of chapters 4 to 14's own test programs had made a `Random`. The fix
is 30 lines: the Field object's class and slot give the field, its
offset is already known, the static base is the statics block.
Evidence: `testprep-bug1-random-before.txt` (269 of 300, the trace, the
line of the program), `testprep-bug1-random-after.txt` (RandomSeed on
both JVMs). Story angle: a differential tester finds what a program
author never thinks of writing.

### 5.2 A semicolon becomes an X (bug 2)

The verify fuzzer, after 10 minutes and 1.7 million inputs, panicked at
`vm/src/verify.rs:96: index out of bounds: the len is 12 but the index is
12`. The input: a havoc mutation (one input in eight is unstructured) had
turned the `;` of a Methodref's descriptor into `X`:
`(LP900020$PtX)Ljava/lang/String;`. The class parser checks the
descriptors of the class's own fields and methods, but a NameAndType's
descriptor only had to be a Utf8; the verifier's `split_method` walks to
the `;` that is not there. HotSpot refuses the file while parsing it:
`ClassFormatError: Method "toString" in class <Unknown> has illegal
signature "(LP900020$PtX)Ljava/lang/String;"`. The fix puts the check in
the parser (JVMS 4.4.2: the descriptor of a Methodref must be a method
descriptor), where WRITERS.md's never-panic promise lives, rather than
in the verifier, so the interpreter, the linker and the NPE messages,
which take the same descriptors apart, are covered too. Evidence:
`testprep-bug2-descriptor.txt` (the fuzz run, chapter 14's cortado
panicking, HotSpot's verdict, the fixed cortado's ClassFormatError).

### 5.3 What HotSpot's verifier really says (bugs 3 to 8)

Chapter 9 promises "the same VerifyError on both JVMs". 2,000 class
files with mutated code, judged by both:

| | chapter 14 | after the fixes |
|---|---|---|
| same verdict and same message (headline, Location, Reason) | 1,457 | 1,783 |
| both accept | 198 | 198 |
| same error, other message | 283 | 18 |
| same headline, other details | 54 | 0 |
| different verdict | 8 | 1 |

(`testprep-verifycmp-before.txt`: chapter 14's verify.rs with today's
harness; `testprep-verifycmp-after.txt`.) What the differences taught:

- HotSpot has 36 bytecodes of its own (0xcb to 0xee: fast_agetfield,
  fast_iaccess_0, nofast_iload, invokehandle...), which its interpreter
  rewrites Java bytecodes into. Its verifier knows their lengths
  (bytecodes.cpp), so a class file holding one passes
  generate_code_data and fails later with "Bad instruction: d5" at
  `fast_zputfield`: internal names leak into VerifyError messages.
  fast_faccess_0 is 4 bytes long (aload_0 + getfield's index), so at the
  end of a method it is "Bad instruction" without the hex.
- `ClassVerifier::verify_error` records the message and returns; it
  does not throw. `pop_stack_2` pops twice with no check in between, so
  for `lushr` on an int and an int the first pop's "Bad type" is
  overwritten by the second's "Operand stack underflow". Arguments,
  field values and returns pop slot by slot with CHECK_VERIFY after
  each, so there the first failure stands.
- "Arguments can't fit into locals" and the LocalVariableTable checks
  belong to ClassFileParser, not the verifier: they come first, they
  name the class file, not the method.
- verify_cp_index and verify_cp_type have different messages.

And two mistakes in the harness first (`testprep-verifycmp-harness.txt`):
801 of 2,000 verdicts differed because VerifyAll defined each mutant in a
child loader whose parent loaded the rest of the program. Same package
name, different loader: a different runtime package (JVMS 5.3), so
HotSpot refused `B extends A` with IllegalAccessError and
`record Num implements Expr` with "cannot implement sealed interface"
before the verifier ran. And with mutations in several methods the two
JVMs named different methods: HotSpot sorts a class's methods by the
address of their name Symbol (Method::sort_methods,
Symbol::fast_compare), so its verification order is not the file's.
`cfuzz sample` now mutates one method per file.

### 5.4 The first divergence was the harness (difftest)

Program P234 printed `b1 threw java.lang.OutOfMemoryError: Java heap
space` on cortado only. HotSpot's default maximum heap on an
e2-standard-2 is 2 GB (MaxHeapSize 2080374784, ergonomic); cortado's is
64 MB. With `-Xmx64m` HotSpot prints the same OutOfMemoryError, byte for
byte. one.sh now gives HotSpot `-Xmx64m`. Evidence:
`testprep-harness-heap.txt`. Compare like with like, heap included.

### 5.5 Smaller ones, for colour

- cargo deadlocked on its own lock: with `--target`, `target/cov/release`
  holds the host's build-script outputs, and I had made it a symlink to
  the target's release directory ("Blocking waiting for file lock on
  build directory", forever).
- The verify fuzzer's own harness made a false positive before the
  comparison caught it: after a mutated `Base` was defined and
  forgotten, the class path's `Base` was loaded again as a new class, so
  `C extends Base` (loaded earlier) was "not assignable to Base".
  define_and_link now puts the old class back.
- A Java `\u` in a comment is a unicode escape: cgen's comment
  "outside ASCII as \uXXXX" made every generated program fail to compile
  ("illegal unicode escape").

### 5.6 The one difference left was javac's (P12335)

Of the final 3,000 programs, one ran differently: HotSpot refused to
start it,

    Error: Unable to initialize main class P12335
    Caused by: java.lang.VerifyError: Inconsistent stackmap frames at branch target 802
      Location: P12335.b5()V @802: bipush
      Reason: Type top (current frame, locals[3]) is not assignable to double (stack map, locals[3])

and cortado stopped with "the native method int
sun.nio.fs.UnixNativeDispatcher.init() is not implemented". cortado's
verifier gives the same VerifyError, word for word (`cfuzz run verify`
on the class); the difference is only that cortado's launcher path
cannot print it (LauncherHelper reaches the file system provider,
chapter 20's natives). The class file is javac's (21.0.13): its
StackMapTable says local 3 holds a double at the `default:` label of a
switch, where the jump from the tableswitch arrives with local 3 empty.
A `double` declared in `case 0:` is in scope in the later cases but not
assigned on that path. minimize.py with `KEEP="Inconsistent stackmap
frames"` (keep a candidate while HotSpot still refuses it) took the
699-line program to 246 lines in 581 tries
(`ch19-testing/java/javac21/P12335.java`, 1-minimal over the methods'
lines): a do/while with `continue`, then an if/else whose else holds
the switch with a `long` declared in `case 0:` that falls through into
`default:`, then a loop with a lambda and a try/finally. Hand-written
programs with only the switch did not fail. The shape matches OpenJDK
bug JDK-8332934, "Do loop with continue with subsequent switch leads to
incorrect stack maps" (title from a web search; the bug page refused
automated reading, so its fix version and whether 21u has the fix were
not confirmed; Ubuntu's javac 21.0.13 still has the bug). Story angle:
a differential tester tests the whole tool chain, and both verifiers
agreeing is how you know it is not the VM.

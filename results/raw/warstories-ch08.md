# War stories, chapter 8 (loading and linking)

## 1. The corruption test found a panic in the jimage reader on its first run

What happened: `jimage/src/tests.rs` builds a small image (six resources, written the way jlink writes them),
then overwrites each byte in turn with 0x00, 0x01, 0x7f, 0x80 and 0xff and reads everything back. The first
run of `cargo test -p jimage` failed: `range start index 427 out of range for slice of length 348` at
`jimage/src/lib.rs:218`, a panic in the reader that is supposed never to panic.

Evidence: the panic message above, from the first `cargo test -p jimage` on jvm2 (the run was not saved
to a file).

Cause: `Image::read(at, n)` checked `n > len - at` with a saturating subtraction. A corrupted location whose
OFFSET pointed past the end of the file and whose size was 0 passed the check (0 > 0 is false), and the
in-memory path sliced `bytes[at..at]` with `at` beyond the end. A zero-length read past the end of a file
looks harmless and is not: the fix also refuses `at > len`. The real lib/modules never does this; a test
that writes garbage did.

## 2. Chapter 7's cortado dies on a class that is its own superclass

What happened: `Circle` loads `CircleA extends CircleB`, where `CircleB extends CircleA` (javac refuses to
compile the cycle, so `compile.sh` compiles `CircleB extends CircleZ` and `rename.py` renames the Utf8
entry in the class file). Chapter 7's cortado (tag ch07) aborts:

```
thread 'main' (60243) has overflowed its stack
fatal runtime error: stack overflow, aborting
exit status 134
```

(`results/raw/ch08-circle-ch07-std2.txt`.)

Cause: `Vm::load` since chapter 4 loads the superclass first, recursively, and nothing remembered which
classes were being loaded, so CircleA -> CircleB -> CircleA -> ... recursed until Rust's stack ran out.
A stack overflow in Rust is an abort, not a panic. HotSpot keeps a placeholder table for classes being
loaded and throws ClassCircularityError (systemDictionary.cpp:468 at jdk-21+35); cortado now keeps a list
of (loader, name) pairs being loaded and throws the same error with the same message, `CircleA`. HotSpot's
stack trace has 18 more frames than cortado's (nine for each of CircleA and CircleB; corrected by the verify pass), all of them the JDK's application class loader, which is
Java code.

## 3. HotSpot loads a class's interfaces before its superclass

What happened: `cortado -Xload:vmclasses.txt` loads the 116 classes HotSpot resolves first, in the same
order. The first 156 lines of HotSpot's `-Xlog:class+load` and cortado's trace name the same 156 classes,
but in four places the order differs: HotSpot loads `java.util.Map` before `java.util.Dictionary`,
`ConcurrentMap` before `AbstractMap`, `RandomAccess` before `AbstractCollection`
(`results/raw/ch08-run-std2.txt`).

Cause: JVMS 5.3.5 resolves the superclass (step 3) before the superinterfaces (step 4), and cortado
follows it. HotSpot's ClassFileParser resolves the superinterfaces while it parses the interfaces array
(parse_interfaces, classFileParser.cpp:797-831) and the superclass afterwards, in
post_process_parsed_stream (classFileParser.cpp:5880-5908). No program can tell, except through a log
or through which of two errors it gets when both a superclass and a superinterface are broken.

## 4. The list of HotSpot's well-known classes changed in an update release

What happened: the first `vmclasses.sh` read vmClassMacros.hpp at the GA tag jdk-21+35, which research
uses everywhere. One of its 116 names, `java.lang.invoke.MethodHandleNatives$CallSiteContext`, failed:
`NoClassDefFoundError`. lib/modules of the lab's JDK, 21.0.13, has no such class (`cjimage list` shows
only `MethodHandleNatives$Constants` and `MethodHandleNatives`), and HotSpot's log does not load it.
Also, three classes were missing from the list (Continuation, UnsafeConstants, Unsafe).

Cause: two. The jdk21u update releases removed CallSiteContext and HotSpot's entry for it; the header
at jdk-21.0.9-ga and jdk-21.0.13-ga no longer has `Context_klass`. And some class names are defined
in vmIntrinsics.hpp (`do_class`), not vmSymbols.hpp (`template`), which the first script read alone.
The script now reads jdk21u at jdk-21.0.13-ga, both headers. Lesson for the book: line numbers at
jdk-21+35 are a fine citation for code that did not change, and the lab's JDK is 21.0.13.

## 5. The first initialization error described the wrong exception

What happened: the first InitFail run on cortado printed
`Caused by: java.lang.ExceptionInInitializerError: Exception java.lang.ExceptionInInitializerError [in thread "main"]`
where HotSpot prints `Exception java.lang.ArithmeticException: / by zero [in thread "main"]`.

Cause: cortado recorded the initialization error after wrapping the exception in
ExceptionInInitializerError (JVMS 5.5 step 11) instead of before. HotSpot records the exception the
initializer threw (InstanceKlass::initialize_impl calls add_initialization_error with it, then throws
the wrapper). Only in step 7, when a superclass failed, is the recorded exception the superclass's
ExceptionInInitializerError, which is why InitSuper's `Sub` says `Exception
java.lang.ExceptionInInitializerError [in thread "main"]` on both JVMs.

## 6. Almost no real java.base class runs before the boot

What happened: the first version of `Uses.java` sorted an int[] with `java.util.Arrays.sort`. cortado stopped
at `java.util.Arrays.<clinit>(pc 0)`: `ldc of a Class is not implemented yet (chapter 10)`. `ArrayDeque`
works until it grows, which calls `Arrays.copyOf` (StopsAt, `results/raw/ch08-run-std2.txt`). While
writing, `Math.abs` also stopped, in `java.lang.Float.<clinit>` (`ldc` of a String, for
`Class.getPrimitiveClass("float")`; that run was not saved).

Cause: javac compiles every class that uses `assert` with a `$assertionsDisabled` field set in
`<clinit>` from `Arrays.class.desiredAssertionStatus()`: a Class object and a native. The box classes ask
for their primitive Class. Most of java.base reaches a String, a Class or a lambda in some initializer.
`LinkedList`, `ArrayList` with enough capacity, `Objects.requireNonNull` and `IOException` do not, and
`Uses.java` uses those.

## 7. Loading all of java.base: slower than HotSpot, and three times the memory

`cortado -Xload` loads and links all 7,633 classes of java.base in 600-1,176 ms (load) plus 29-40 ms
(link); HotSpot's C++ loader takes 391-411 ms for the same list through `Class.forName(name, false,
null)` under -Xint. Whole process 770 +/- 9 ms against 565 +/- 6 ms; max RSS 266 MB against 77 MB
(`results/raw/ch08-load-std2.txt`). perf: about a third of cortado's samples are in malloc and free,
5-6 % converting UTF-16 back to Rust strings, 5 % in ConstantPool::parse. Chapter 3's parser keeps every
string of every class twice (UTF-16 units and a Rust string) and every attribute parsed; HotSpot interns
names in one symbol table and keeps only what it needs.

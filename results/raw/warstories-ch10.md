# War stories, chapter 10 (booting java.base)

## 1. Hello printed on the first run of the boot

What happened: the first build of the boot (well-known classes, the java.lang phase in HotSpot's order,
`System.initPhase1`, and the Rust natives written from the JDK's sources before running anything) printed
`Hello` on its first run on jvm2: 54 natives called, 291 classes loaded, 72,288 bytes of heap, the java.lang
phase in 23 ms. The crash deep in java.base that I expected did not come; the bugs came from the next programs.

Evidence: the first `-Xtrace:natives,startuptime,heap` run (not saved; the same output, with one more native
after war story 3, is in `results/raw/ch10-run-std2.txt`).

Cause: chapters 4 to 9 had already run, verified and compared against HotSpot most of what the boot needs
(chapter 8 loaded and linked all of java.base, chapter 9 verified it), and the natives were written from
HotSpot's and libjava's sources rather than guessed.

## 2. invokeinterface on a method of Object (a chapter 6 bug)

What happened: WordCount, the first program with a HashMap, died with
`IncompatibleClassChangeError: Class java.util.HashMap$EntrySet does not implement the requested interface
java.util.Collection` at `ArrayList.<init>(Collection)`, bci 22.

Evidence: `javap -c --module java.base java.util.ArrayList`: bci 22 is
`invokeinterface #52, 1 // InterfaceMethod java/util/Collection.getClass:()Ljava/lang/Class;`. javac compiles
`c.getClass()` on an interface-typed `c` as invokeinterface. JVMS 5.4.3.4 resolves it to `Object.getClass`
(Object's public methods come second in interface method resolution). `-Xtrace:vtable` showed that EntrySet's
itable has a Collection part, but chapter 6's interpreter looked for the itable part of the resolved method's
class, Object, which is not an interface: none found, ICCE.

Cause and fix: chapter 6 never met an Object method called through an interface. HotSpot's template interpreter
special-cases it ("Special case of invokeinterface called for virtual method of java.lang.Object",
templateTable_x86.cpp:3802-3808) and dispatches through the vtable. `link.rs` `resolve_virtual` now makes such an
invokeinterface a vtable entry.

## 3. A null instead of an empty AccessControlContext

What happened: the native list (natives.sh) matched HotSpot's order except that HotSpot called
`AccessController.getInheritedAccessControlContext` right after `getStackAccessControlContext` and cortado
never called it.

Cause: cortado's `getStackAccessControlContext` returned null ("no context"). HotSpot's
`JVM_GetStackAccessControlContext` (jvm.cpp:1286) returns null only for a privileged frame without a context;
otherwise it allocates an `AccessControlContext` with no domains. `AccessController.getContext()` treats the two
differently: for an object it calls `optimize()`, which asks for the inherited context. cortado now returns the
same object HotSpot does, and the two lists agree on that native.

## 4. checkcast of null loaded java.lang.Void

What happened: classes.sh found one class cortado loaded during initPhase1 and HotSpot did not:
`java.lang.Void`. HotSpot loads it at line 484 of 488 of its log, at the end of the run.

Evidence: `-Xtrace:class+load,call` showed it loaded right after `Properties.<init>(Properties, int)`, which
calls `super((Void) null)` (Properties.java:208), compiled as `aconst_null; checkcast java/lang/Void`.

Cause: chapter 6's checkcast resolved the class before testing the value. HotSpot tests for null first and does
not touch the constant pool entry (templateTable_x86.cpp:4128-4132). The JVMS allows either (resolution may be
lazy), but only HotSpot's loads the same classes. Fixed in checkcast and instanceof; the two JVMs now load the
same 281 classes by the end of initPhase1.

## 5. Calls that need files and environment stop, as they should

Smaller ones while writing the test programs: `Class.forName` initializes `ClassLoader`, whose
`registerNatives` cortado first sent to chapter 12 (the chapter-guessing rule looked at the class name); it is a
no-op now. `new File("")` reaches `UnixFileSystem.initIDs` and `System.getenv` reaches
`ProcessImpl.init` (through `ProcessEnvironment`): files and processes are chapter 12's, and the test program
`Props` no longer uses them. `ProcessEnvironment.environ` is implemented.

## 6. Without a collector, the uncaught-exception handler runs out of memory too

What happened: chapter 5's Churn (10 million objects, none kept) now ends with
`Exception: java.lang.OutOfMemoryError thrown from the UncaughtExceptionHandler in thread "main"` instead of a
stack trace.

Cause: the heap is full when the preallocated OutOfMemoryError is thrown; `Thread.dispatchUncaughtException`
is Java code that allocates to print, and fails with another OutOfMemoryError. HotSpot's `JavaThread::exit`
prints exactly that sentence for an exception out of the handler (javaThread.cpp:792-796), and cortado copies
it. HotSpot with Epsilon (no collection) and -Xmx64m ends sooner, after 2 million objects, with "Terminating due
to java.lang.OutOfMemoryError: Java heap space", exit status 3 (Epsilon turns on ExitOnOutOfMemoryError).

## 7. The second println costs fewer calls than the first, and most of its natives are locks

calls.sh: the first `System.out.println("Hello")` makes 359 calls (41 natives, 4 initializers), the second 320
calls, 34 natives: 20 `Thread.currentThread` and 10 `Unsafe.compareAndSetInt`, the InternalLock
(ReentrantLock) that PrintStream uses since JDK 21 instead of synchronized. My first count was wrong: I split
the trace at the line `Hello` on standard output, but the trace of the rest of the first println (unlock,
flush) comes after the bytes are written, so the "second" call looked bigger than the first. The script now
splits at main's own calls.

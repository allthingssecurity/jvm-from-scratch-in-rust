# War stories, chapter 15 (threads and monitors)

## 1. A native's arguments went stale while another thread collected

With threads, the first `stress.sh` run (every allocation a collection, every collection verified) failed two
programs that had passed in chapter 14: `Reflect` (chapter 12) and `Refs` (chapter 14). `Refs` died in
`System.arraycopy` with a class word of `0xffffffff`, a free chunk: the source array had been collected, or
rather moved, under the copy. A native's arguments were taken off the Java operand stack into a Rust buffer
before the call. In chapter 14 that was safe: only the calling thread collects, and natives that allocate
re-read their arguments after it. Now a native that blocks, or a native that polls, lets another thread
collect, and the moving collector rewrote every frame it could see but not the Rust buffer. Fix: the arguments
are published in the thread's `extra` and `extra_refs` (interp.rs), which the collector visits with the frames
(`Threads::each` in gc.rs). Afterwards all programs passed under stress and verification.

## 2. Contended locks spent their time in the kernel

The first inflated monitor was a `Mutex<State>` plus a `Condvar`, entered by every thread for every
monitorenter of an inflated lock. Two threads taking one lock in turn (Locks.java) cost 960 ns per lock on jvm1, an
e2-standard-2 (an exploratory run, not recorded), against 126-133 ns for HotSpot's interpreter, and `perf` put half the time in futex system calls:
each unlock woke the other thread, which found the lock taken again by the time it ran. HotSpot's
ObjectMonitor owns the lock through an atomic owner word and spins before parking (`ObjectMonitor::TrySpin`,
objectMonitor.cpp). Rewriting the monitor the same way (an `AtomicU64` owner taken with one CAS, a thousand
spins on it, then the condvar) and the monitor table behind an `RwLock` brought it to 264 ns on the same VM; the
recorded runs on jvm2 are 252-273 ns (`ch15-locks-std2.txt`).

## 3. The store-buffering test found almost nothing to find on cortado

`Sb.java` runs the classic store-buffering litmus test (x = 1; r1 = y against y = 1; r2 = x) in rounds of 1024
pairs on two threads. In `jmm.sh`'s 2,048,000 tests per case, HotSpot's interpreter shows (0, 0) for plain fields
58 times, C2 7,754 times, and neither ever for volatile fields (`ch15-run-std2.txt`). cortado showed (0, 0) zero
times in every case, including `-Xjmm:release`, where volatile stores compile to a plain `mov` (fences.sh shows
the instructions). An earlier run of the same script (overwritten when run.sh was recorded again) had shown one.
Between cortado's store and its next load lie a dispatch, a bounds check and the interpreter's loop, so the store
has usually drained from the store buffer by the time the load runs. `sb.sh` ran the cortado cases for
102,400,000 tests each: 32 with `-Xjmm:release`, 8 with plain fields, 0 with volatile fields
(`ch15-jmm-std2.txt`). The fence matters; seeing why takes fifty times more tries than on HotSpot.

## 4. Thread numbering needed a field offset nobody had asked for

The first thread program stopped in `Thread.<init>` with `UnsupportedOperationException` from cortado's
`Unsafe.objectFieldOffset1`: `Thread$ThreadNumbering`, which names threads "Thread-0", "Thread-1", gets its
counter's offset with `Unsafe.staticFieldOffset(Field)` and `staticFieldBase(Field)`, the reflective forms,
which chapters 10 to 14 never reached. They now read the slot out of the Field object (`reflected_field` in
natives/unsafe_.rs).

## 5. A sleeping waiter that was never taken off the list

Object.wait(ms) put the thread on the monitor's wait list and, after a timeout, removed it with
`retain(|w| !std::ptr::eq(&w.1, &notified))`. That compares the address of the list's Arc with the address
of the local Arc: never equal, so a thread that timed out stayed on the list, and a later notify() could be
spent on it while a real waiter slept on. `Arc::ptr_eq` compares what the two point to. Found while reading
the code for a listing, before any test failed.

## 6. One atomic count per call

After the refactor for threads, the single-threaded programs were slower: chapter 4's Fib 535 ms against 341 ms
for the chapter 14 build, Sieve 12.1 s against 10.3 s, Churn 4.76 s against 3.08 s (speed.sh on jvm1, an
e2-standard-2; an exploratory run, not recorded: the build it measured no longer exists).
Chapter 14 kept classes and methods in `Rc`s, which became `Arc`s, and every call cloned the method and class of
the new frame: two atomic increments and decrements per invoke. Since cortado never unloads a class, they are
now `&'static` references made with `Box::leak`, with no count at all. The recorded run after the change is
`results/raw/ch15-speed-std2.txt`. The change itself had a bug that the unit tests caught at once: the
`Arc::ptr_eq(x, m)` calls became `std::ptr::eq(x, m)`, where `x` and `m` were now `&&Method`, so they compared
the addresses of two references, never equal, and every vtable lookup by identity failed ("a vtable entry for
every method"). They compare the methods now (`same_method`).

## 7. kill -TERM needs the file system

`signals.sh`'s first version sent SIGTERM to a program with a shutdown hook. HotSpot exits with status 143 after
running the hook. cortado's Signal Dispatcher dispatched the signal correctly, and the JDK's handler thread then
died in `sun.nio.fs.UnixNativeDispatcher.init`, a native cortado does not have. In JDK 21 `Shutdown.exit` calls
`logRuntimeExit` before anything else (Shutdown.java:160, 175-192): `System.getLogger("java.lang.Runtime")`, which
with java.logging in the image reads the logging configuration through java.nio.file. Every `System.exit` takes
that path; chapters 10 to 14 never called it from a program whose output was compared. The SIGHUP test with a Java
handler shows the dispatcher itself works; SIGTERM waits for chapter 20's file-system natives.

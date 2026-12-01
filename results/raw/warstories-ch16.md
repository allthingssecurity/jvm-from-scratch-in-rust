# War stories, chapter 16 (a template JIT, merged onto chapter 15)

Each with the evidence file. The prototype's own stories (the operand-length bug, MIN/-1, code size, the nanoTime
hash salt) are in `code/jit-prep-NOTES.md` on branch `jit-prep`; only MIN/-1 was re-run here.

1. **invokespecial and invokevirtual shared one cache slot** (`ch16-supercall-std2.txt`). Found by the Spring Boot
   experiment (branch `spring-check`, commit 162352d) and folded into this snapshot. One Methodref used as
   `super.m()` (invokespecial) and `x.m()` (invokevirtual) in one class: whichever resolved first wrote
   `Class::cache[index]` for both. On chapter 15's cortado, `SuperCall` prints `Base Base` for the special-first
   order (invokevirtual called Base.m directly, silently wrong) and panics with `unreachable!("invokespecial
   resolves to a method")` (exit 101) for the virtual-first order. The template compiler's `CallSite` was built
   from the same slot and had the same flaw. Fix: `Class::special`, a cache of its own for invokespecial, as
   HotSpot's ConstantPoolCacheEntry keeps b1/b2 (cpCache.hpp, notes-ch16.md). After: both orders right,
   interpreted and with every method compiled.

2. **A card-mark test that passed without the card mark** (`ch16-warstories-std2.txt`, nocard). The first
   `Links.java` stored young nodes into old ones round after round and printed the right sum under `-Xgc:verify`
   even in a copy of cortado with the compiled card mark removed (`warstories.sh nocard`, first run, session
   output; the record shows the second version). Cause: a young collection re-dirties the card of every old object
   that still points at a young one, so after the first collection the old nodes' cards stayed dirty whatever the
   compiled code did, and the only store that mattered was done by the interpreter before `link` was compiled. The
   second version clears the links (`link(n, null)`) between rounds, so a collection leaves the cards clean; then
   verify fails: `verify (before a young collection): old Links$Node@2839560 +8 holds young 2216760 on a clean
   card`, exit 101. With the card mark: right sum.

3. **The prototype's mprotect code cache under threads** (`ch16-warstories-std2.txt`, flip). Predicted by the
   jit-prep notes ("flips whole pages RW during an install ... not with several [threads]"), designed out before
   the first threaded run, then put back in a copy: `Hello` with `-Xjit:threshold=0` (compiler thread installing
   while main runs compiled code) died with SIGSEGV in 10 of 10 runs (exit 139); the two-view cache, 0 of 10.

4. **No safepoint poll in compiled loops** (`ch16-warstories-std2.txt`, nopoll). `Spin` with polls only at returns:
   108 safepoints, reaching them took a median of 774,667,520 ns (up to 814,775,726 ns) instead of 8,141 ns.

5. **No GC point in compiled allocations** (`ch16-warstories-std2.txt`, nogc). The lead reported that the branch
   `opt-prep` hit this (AWFY Storage out of memory). Here, with `Garbage` (all allocation in a compiled method):
   51 collections, 1 young and 50 full, instead of 360 young; no OutOfMemoryError, because the interpreter's own GC
   points still run full collections. A first attempt with AWFY Storage 10x15 at -Xmx64m showed no difference (16
   young collections either way; session output in `out/warstories1.txt` on jvm2): Storage allocates enough in
   interpreted code to keep collecting.

6. **29,614 bail-outs from one string concatenation** (observed during the merge, not recorded). With the
   prototype's rule that method handle intrinsics and invokedynamic are the interpreter's, `SuperCall` (whose
   `both` concatenates two strings) reported `29614 bail-outs to the interpreter: invokestatic 14906,
   invokevirtual 12705, invokedynamic 1593, ldc 410` with `-Xjit`: every compiled LambdaForm method stopped at its
   first linkTo/invokeBasic call, on every call. Taking intrinsics and linked invokedynamic in the helper: 410
   (`ldc 410`); the last 410 were class literals whose cache entry held `Entry::Class` (resolved by `new` or a
   cast), not the `Class` object; the ldc helper now makes the mirror: 0.

7. **perf could not name compiled methods** (`ch16-profile-c4.txt`, and session output). The first two-view cache
   used `memfd_create`; `perf report` showed samples as `0x000000000000d077` (offsets in
   `/memfd:cortado-code (deleted)`), because perf reads `/tmp/perf-PID.map` only for anonymous mappings. A
   `MAP_SHARED|MAP_ANONYMOUS` mapping duplicated by `mremap(old, 0, size, MREMAP_MAYMOVE)` is anonymous memory to
   perf (`/dev/zero (deleted)`), and the profile shows `Fib.fib(I)I`.

8. **A racy test of the poll** (jit crate's tests). `a_loop_polls_at_its_back_edge_and_its_return` counted the
   poll helper's calls in a static, which `a_poll_can_send_the_frame_to_the_interpreter` also called from
   another test thread: it failed once on the C4 (4 test threads) after passing on jvm2. The helper now counts
   only the calls the first test makes.

9. **A deadlock in chapter 15's Thread.start0 under stress** (`ch16-hang-c4.txt`). The first stress difftest on the
   C4 (second mode, `-Xjit -Xgc:stress,verify`) hung in the *interpreted* run of chapter 15's `Counter`: 22 minutes,
   0 s of CPU. gdb: a thread in `Vm::collect` (from `native_gc_point`) waiting for the others to stop; main in
   `Safepoint::register` (from `Vm::spawn`, from `Thread.start0`) waiting on the same condition variable for
   `collecting` to clear. register's wait was for a collection that could only be requested, never running, since
   its caller is a running thread the collector waits for. Fix (safepoint.rs): register only counts the new thread.
   After the fix, five stress runs of Counter on the C4 finished (`ch16-hang-fixed-c4.txt`). Not a JIT
   bug; reported to the lead.

10. **Pools: a name recorded before its class** (`../verify/ch15-pools-race-jvmv-std.txt`,
    `../verify/ch15-pools-fixed300-jvmv-std.txt`, found by the verifier, fix passed on by the lead). `Loader::define`
    and the array-class path wrote `by_name` before pushing the class into the table; `lookup` reads `by_name`
    without the loader lock, so another thread could get an id whose slot was still empty: `cortado: no class 747`
    (loader.rs:335) and `no class 736` (mirror.rs:32), then a hang. Fixed by pushing first. With the hang,
    `timeout`'s single SIGTERM did nothing (its shutdown runs in Java, which was stuck); a second SIGINT or SIGTERM
    now `_exit`s from the signal handler (signals.rs).

11. **Lab note**: `pkill -f` with a pattern that also matches the ssh command line (here `difftest`, in a `cat
   .../difftest.txt` of the same command) kills the ssh session itself, as the prototype's notes warned.

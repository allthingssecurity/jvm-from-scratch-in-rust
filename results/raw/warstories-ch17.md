# War stories, chapter 17 (an optimizing JIT, ported onto chapter 16)

The prototype's own stories (branch `opt-prep`, `code/opt-prep-NOTES.md` section 8, evidence in
`results/raw/optprep-*.txt` on that branch) are cited there; the two below that belong to this chapter were put back
into the merged code and run again (`code/ch17-opt-jit/warstories.sh`, `ch17-warstories-std2.txt`).

1. **An OSR entry no path reaches** (prototype story 3, reproduced on the merged code; `ch17-warstories-std2.txt`,
   osrentry). In `Integer$IntegerCache.<clinit>` every `getstatic` of the class's own fields is a `Leave` (chapter 8
   caches a static entry only once its class is initialized), so no path in the graph reaches the loop header and
   the builder makes no OSR entry. Without the refusal (`if self.o.osr_pc.is_some() && self.f.osr.is_none()` in
   build.rs), the code generator starts at the method's entry: entered at the loop, the code runs from pc 0, leaves
   at the first `getstatic`, and the interpreter, told the frame is at pc 0, runs the initializer again. On the
   prototype, before it had a cap on OSR recompilations, every program ran out of heap during the boot. On the merged
   code, which has the cap, `Fib` with `-Xjit:opt,threshold=0,sync` prints the right `832040` and exits 0 after 4 OSR
   compilations of `<clinit>` and 40 deoptimizations to its pc 0: the initializer ran from the start 40 times. The cap
   turned a crash into a silent wrong execution, visible only in `-Xtrace:jit`.

2. **No safepoint after invalidation** (new with threads; `ch17-warstories-std2.txt`, nohandshake). The prototype
   invalidated code and let running activations notice at their next call return; with one thread that was enough.
   With threads, `Retype`'s worker runs an OSR-compiled loop that inlined `measure()` and `Circle.area()` by class
   hierarchy analysis and calls nothing. In a copy of cortado without `opt_handshake`'s safepoint, the worker never
   takes a poll's slow path after `Square` is linked (no collection asks for one), reads every `Square`'s side through
   `Circle.area()`'s code as a radius, and stops after its limit: `worker: circles true, squares 0, wrong 1000`, in 3
   of 3 runs. With the safepoint: `squares 100000, wrong 0`, the worker leaving the code at pc 77
   (`ch17-retype-std2.txt`).

3. **The port made template-compiled calls slower** (observed while porting, session output on jvm2, not recorded
   in a file). The first merged build ran chapter 16's template code for `fib(30)` (`Rounds`, `-Xjit`) in 88.6 to
   97.8 ms per round, against 60.9 to 61.6 ms for the ch16 snapshot (`ch16-bench-std2.txt`), with the optimizing tier
   off. Two causes, found with `perf` (cpu-clock on the e2) and `objdump`: (a) the prototype's `Ctx` carried 32 words
   for the exit stub to save registers in, and `enter_compiled` builds a fresh, zeroed `Ctx` for every compiled call:
   256 more bytes cleared per call. The exit stub now saves the registers on the native stack and passes their address
   to `deopt`. (b) `call_compiled` had gained a seventh argument; on x86-64 System V the seventh integer argument goes
   on the stack, and the call from `jit_call_site`, a `jmp` in chapter 16's build, became a `call` with stack
   adjustments; `jit_call_site`'s own frame grew from one saved register to four, because the new invokeinterface
   selection and the enum layout it brought (an `Option<usize>` niche) were in the same function. Six arguments, a tag
   byte for `Target` (`#[repr(u8)]`) and the uncommon cases moved to `jit_call_other` brought it back to 63.8 to 65.4 ms
   against 60.7 to 61.5 for ch16 in the same session.

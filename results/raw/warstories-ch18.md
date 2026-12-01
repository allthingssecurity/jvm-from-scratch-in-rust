# War stories, chapter 18 (an optimizing JIT: code quality)

The prototype's stories (branch `opt-prep`, `code/opt-prep-NOTES.md` section 8) that belong to this chapter were put
back into the merged code and run again (`code/ch18-codegen/warstories.sh`, `ch18-warstories-std2.txt`); one new
bug was found while writing the chapter.

1. **A null check that removed itself** (prototype story 1, reproduced; nonnull). When the builder inlined a method,
   it emitted the receiver's `NullCheck` and then added the receiver to `nonnull`, the set of values "non-null by
   definition", which the null-check pass trusts everywhere, including at the check that put it there. In a copy of
   cortado with that line back, chapter 7's `Npe` with `-Xjit:opt,threshold=0,sync` loses case 10's output: the
   `NullPointerException` ("Cannot invoke "Npe.viaThis()" because "<local0>" is null") and its two stack lines are
   missing; the call ran on null. With the fix: the same as `-Xint`.

2. **An oop map that listed garbage** (prototype story 4, reproduced; intervals). Taking each call's live-across set
   from the intervals (`start < p && end > p`) instead of the exact liveness: `Intrinsics` with every method
   optimized under `-Xgc:stress,verify` stops with `young collection: 256 has class word 0xffffffff, not an object`
   (gc.rs:1155), a panic in a function that cannot unwind, exit status 134. The prototype's run said 255
   (`optprep-bug-oopmap.txt`). Which value of `Intrinsics.main` the slot belonged to was not traced, there or here.
   With exact liveness: the 13 lines HotSpot prints.

3. **A range check removed for a counter that wraps** (new, found while writing; stride). `non_negative` accepted
   a loop counter that grows by any positive constant, with the comment "while it stays below a length, it cannot
   wrap". It can: `for (int i = 5; i < a.length; i += 0x7ffffffe)` goes from 5 to -2147483645, which `i < a.length`
   lets through, and `a[i]` then had no check. `Checks.stride` (added for this) with the old rule:
   `Segmentation fault (core dumped)`, exit status 139, where HotSpot and the interpreter throw
   `Index -2147483645 out of bounds for length 100`. The prototype had the same rule. Fixed by accepting a step of 1
   only (a counter below a length plus 1 cannot pass Integer.MAX_VALUE). Found by reading the code for this chapter;
   the difftest could not have found it, since no earlier program has such a loop.

4. **A frame record that does not cover the frame** (prototype story 2, does not reproduce; frame). On the
   prototype, chapter 14's `Roots` counted 2,491,159 instead of 1,500,015 with every method optimized, because the
   collector ran the Reference Handler's Java code on the collecting thread, framed at the top record's `sp`, over
   the compiled frame's save slots; `opt_stop` now makes the record cover the frame. On the merged code, taking that
   line out changes nothing: `Roots` prints `stacked 1500015` and 108 young collections either way. Chapter 15 gave
   the Reference Handler its own thread, so no Java code runs inside a collection on the collecting thread any more.
   The fix stays, for any helper that calls Java from Rust.

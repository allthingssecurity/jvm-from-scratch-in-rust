# War stories, chapter 14 (generations)

## 1. Objects copied twice

The first `stress.sh` run with `-Xgc:stress,verify` failed six programs, all of them ones that link call sites
(Concat, Concats, Lambda, Lambdas, Traces) or call into C (Bridge). Each panicked in `gc::object_size` with
`index out of bounds: the len is 620 but the index is 4294967293`, from `verify_heap` after a young collection.
4294967293 is `u32::MAX - 2`, the FORWARDED class word: an object in the new survivor space had itself been
forwarded, so something had copied a copy. A young collection evacuated roots and statics first, then scanned the
old objects on dirty cards. An object promoted while the roots were evacuated could land in a free chunk on one
of those dirty cards; it was then scanned twice, once from the promoted list and once from its card, and the
second scan found its fields already holding to-space addresses. Those are young and not forwarded, so
`evacuate` copied them again, and the first copy was left with a forwarding header in the space that survives.
Fix: an address in to-space is already a copy (`Heap::in_to`), as HotSpot's scavenge closures only copy objects
below the young generation's boundary that are not forwarded. After the fix: 76 of 76 programs the same under
stress and verification.

## 2. Every SoftReference cleared at the first collection

`-Xtrace:gc`'s summary of Churn, Trees and Roots each said `references cleared: 1 soft`, programs that make no
soft references. The JDK makes some (Class.reflectionData, for one), and the LRU policy compares
`SoftReference.clock - timestamp` with one second per free megabyte. cortado set the clock at each collection,
so a reference made during the boot had timestamp 0 and looked fifty years old. HotSpot sets the clock when the
reference processor starts (`ReferenceProcessor::init_statics`). Fix: the boot sets `SoftReference.clock` right
after initializing the class. Afterwards the soft count is 0 for those programs.

## 3. Promotion failed

`Refs` keeps a 4 MB array under a SoftReference and allocates 256 KB arrays until OutOfMemoryError. The first
version panicked: `promotion failed: 262160 bytes`. The young collection's guarantee (`young_is_safe`) counted the
old generation's free chunks and the space above `top`, and there were enough bytes, but in chunks too small for
a 256 KB array. HotSpot's `TenuredGeneration::promotion_attempt_is_safe` counts `max_contiguous_available()` only,
and its old generation is compacted, so contiguous is all there is. cortado's is not compacted. Fix: count only
the space above `top`; when that is too small, a full collection runs first. The same program now prints the
same four lines as HotSpot.

## 4. A queue that waits

`Refs` first checked that nothing else was enqueued with `q.remove(100)`. On cortado that stopped:
`Unsafe.park and unpark is not implemented yet (chapter 15)`, from `AbstractQueuedSynchronizer$ConditionObject.await`
under `ReferenceQueue.remove0`. In JDK 21 a ReferenceQueue waits on a ReentrantLock's Condition, which parks the
thread; with one thread nothing could ever unpark it. The program uses `q.poll()` now. The two `remove(5000)`
calls before it return at once, because cortado has done the Reference Handler's work by the time
`System.gc()` returns.

## 5. The two references came out in the other order

HotSpot printed `enqueued: weak, phantom`, cortado `phantom, weak`. HotSpot processes soft, weak and final
references before phantom ones (`RefProcPhases`: SoftWeakFinalRefsPhase, KeepAliveFinalRefsPhase,
PhantomRefsPhase); cortado processed them in the order it found them. cortado now uses HotSpot's order, and the
program sorts the names, since no JVM promises an order.

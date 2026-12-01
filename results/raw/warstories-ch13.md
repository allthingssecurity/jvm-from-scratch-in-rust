# War stories, chapter 13 (mark and sweep)

## 1. A String held only by Rust, freed by an initializer

The first `-Xgc:stress` run of Hello panicked: `index out of bounds: the len is 468 but the index is 4294967295` at
the receiver check of invokevirtual, the class word of a freed (0xff-filled) object. `-Xtrace:gc,call` showed the
second collection inside `sun/launcher/LauncherHelper.<clinit>()V (from the VM)`, right before
`checkAndLoadMain`. The launcher's Rust (`call_main`) made the String with the class name, then called
`call_static`, which initializes the class first: the initializer ran at a GC point, nothing but a Rust local held
the String, and it was swept. Fix: GC points collect only from `main` on (gc.enabled set around main's call_java)
and never inside Java code that Rust called (nesting > 1).

## 2. Marking a static block corrupted a static field

Under stress, Reflect stopped after `x = 30, y = 4` with `heap access at 2147869200..2147869204 outside 8..780072`:
2147869200 is 0x80000000 + a small offset, a reference with bit 31 set. `Field.get` on a static field goes
through a method handle that keeps `Unsafe.staticFieldBase(...)`, which in cortado is the address of the class's
static block (chapter 11), not an object. Marking treated it as an object and set the mark bit, bit 31 of the
first 4 bytes of the block, which is the first static field. Fix: every candidate is checked against a bitmap of
object starts made at the start of each collection; a static block is not an object start and is never freed.

## 3. A bootstrap method with a full heap

`Trees` with `-Xms16m -Xmx16m` threw OutOfMemoryError after two collections. A debug print in `allocate` showed
`nesting 2`: the concatenation in the program's first `println` after the loop links its call site by running
`StringConcatFactory` from Rust, which allocates hundreds of objects, and Java code called from Rust has no GC
point that may collect. The heap was full of dead trees. Fix: GC points before initializers, linking and
VM-made exceptions (pending work in the interpreter loop, and `throw`), collecting when less than a quarter of
the heap is free.

## 4. One GC per allocation at the end of the heap

`Full` (live arrays until the heap is full) took 121 collections where HotSpot takes 9: the GC point's threshold
was capacity/16 (1 MB of 16), and once the live data was within 1 MB of the top every allocation of 8 KB collected
and freed nothing. Fix: a fixed reserve of 64 KB (then 2 collections with -Xms16m -Xmx16m).

## 5. Stress versus a big program

`stress.sh` first included chapter 5's `Trees` (20 trees of 131,071 nodes, 2.6 million allocations): with a full
collection at each one it ran for minutes and was killed. Allocation-heavy programs are left out of the stress
list.

## 6. The heap grew without collecting

`sizing.sh` (Full from -Xms8m to -Xmx64m) showed one collection at 7 MB and the next at 63 MB. A debug print in
`gc_wanted` showed why: the trigger compared `used` (allocated minus free chunks) with the capacity, but the free
chunks were the ArrayList's old backing arrays, smaller than the 8208 bytes asked for, so `alloc` failed with
`used` still under the threshold, and `allocate` grew the capacity instead (13,722,696 to 17,153,376 bytes at
used 13,641,896). Fix: a GC point collects when no free chunk fits the request and the space above `top` would
keep less than the reserve, which is what "allocation failure" means. Now the capacity grows 8, 13, 21, 35, 59,
64 MB, one collection per step (results/raw/ch13-run-std2.txt; results/raw/ch13-sizing-std2.txt is the
run before the fix, GC(0) at 7 MB and GC(1) at 63 MB).

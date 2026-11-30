# War stories, chapter 4

## HotSpot's interpreter cannot recurse 10,000 deep; cortado can

What happened: the first Calls.java ended with `Out.println(depth(10000))`, a one-int recursion 10,000 deep.
compare.sh reported a difference: cortado printed 10000, `java -Xint` threw StackOverflowError (1,025 lines of
trace, exit status 1).

Evidence: first run of compare.sh on jvm2 (output not kept; reproduced by HowDeep.java, results/raw/ch04-run-*.txt):
HotSpot -Xint reaches 9,838 frames of `down(int)` on its default 1 MB thread stack; with the JIT on, 20,028 (jvm2)
and 21,212 (jvm-micro4), varying with when the method is compiled. cortado's Deep stops at 1,048,574 frames, the
2^20-slot array, using 51 MB (40 MB of it the Vec of 40-byte frame records).

Cause: ThreadStackSize is 1024 KB on linux-x86_64 (globals_linux_x86.hpp:34) and an interpreted frame has an
11-word fixed part (frame_x86.hpp); cortado's limit is its slot array, and a frame of `down` advances it by one
slot because the argument overlaps the caller's stack. Calls.java now recurses 5,000 deep.

## HotSpot's interpreter finds a zero divisor with SIGFPE

What happened: looking for HotSpot's zero test in TemplateTable::idiv, there was none. `strace -f -e
signal=SIGFPE java -Xint DivZero` shows one `SIGFPE {si_code=FPE_INTDIV}`; the program still gets
ArithmeticException with the right stack.

Cause: templateTable_x86.cpp:1380 (`corrected_idivl` only handles MIN_VALUE / -1), os_linux_x86.cpp:276 (SIGFPE
FPE_INTDIV -> continuation_for_implicit_exception), sharedRuntime.cpp:846 (`Interpreter::contains(pc)` ->
throw_ArithmeticException_entry). ldiv tests explicitly ("generate explicit div0 check", line 1422).

## javac folds the arithmetic we wanted to test

The first IntMath and FloatMath wrote `(byte) 200`, `0.1 + 0.2`, `Double.MAX_VALUE * 2` as literals. javac folds
constant expressions, so the class files held `bipush -56` and `ldc2_w` constants and the VM executed none of the
conversions or operations. The tests now pass every value through a local variable or a parameter.

## A unit test with the wrong opcode

`longs_take_two_slots` first failed: the hand-assembled code used 0x41 (`lstore_2`) for `lstore_3`, overwriting the
int argument in local 2. A reminder of why chapter 9's verifier exists: cortado executed it without complaint,
because nothing checks that local 2 holds an int when `lstore_2` overwrites half a long's worth of it.

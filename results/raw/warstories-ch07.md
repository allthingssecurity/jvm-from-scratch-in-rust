# War stories, chapter 7

## A recursion that never overflowed

What happened: the first run of Catch.java was killed (exit status 137) at its StackOverflowError test, and a
smaller program died with "memory allocation of 3221225472 bytes failed" after 4.3 s and 1.5 GB.

Cause: `static void down() { depth++; down(); }` has no arguments, no locals, and a frame of cortado's needs
`max_locals + max_stack` slots above its base, which for a call with no arguments is the caller's stack pointer:
the next frame starts where this one started. So every frame of `down` took zero slots of the 2^20-slot array,
the only limit chapter 4 set, and the `Vec` of frame records grew (doubling, to 3 GB) instead. Chapter 4's
`down(int)` passed an argument, which costs one slot per frame, and never showed it. HotSpot's frames always take
bytes of the native stack (return address, saved registers, the interpreter's fixed part).

Fix: a second limit, MAX_FRAMES = 2^20 frame records, checked with the slot limit before every call and every
initializer frame (vm/src/interp.rs). Chapter 4's Deep still stops at 1,048,574 frames, on slots.

## The first frame of a StackOverflowError

Overflow.java's uncaught StackOverflowError prints 1024 frames on both JVMs, all equal except the first: HotSpot
`at Overflow.down(Overflow.java:4)` (the method's first line, bci 0), cortado `Overflow.java:5` (the recursive
call). cortado checks for room in the caller before pushing the callee's frame; HotSpot's interpreter bangs the
stack in the callee's entry code "after the frame is setup, since the exception handling code expects to find a
valid interpreter frame on the stack" (templateInterpreterGenerator_x86.cpp:732-734). Kept as a documented
difference (results/raw/ch07-run-std2.txt).

## HotSpot's overpass method shows up in a stack trace

CallSideV (chapter 6's default-method conflict through invokevirtual) gives the same exception and message on both,
but HotSpot's trace has an extra first frame `at Both.side(Both.java)`: the overpass HotSpot generates is real
bytecode in class Both, with no LineNumberTable, and it is the frame that throws. cortado's conflict method has no
code; the invoke throws before a frame exists.

## A stand-in field of the wrong type

The first run with the stand-ins stopped every exception with "no class java.lang.ArithmeticException on the class
path": the classes were there, but the VM looks up Throwable's fields by name and type, and the stand-in declared
`backtrace` as an int while the VM (like the JDK) expects an Object holding an array. With no fields found, the VM
fell back to stopping. Fixed in Throwable.java; the fallback message now says what is missing.

## Unwinding through ten frames is cheaper than returning through them

ThrowDeep minus DeepNone comes out at -26 ns per throw on cortado (results/raw/ch07-bench-std2.txt): popping ten
frames without a handler in a Rust loop costs less than executing ten `return` instructions through the dispatch
loop. HotSpot -Xint pays about 84 ns per frame, in InterpreterRuntime::exception_handler_for_exception and the
return-address lookup (results/raw/ch07-profile-std2.txt).

# War stories, chapter 9 (the verifier)

## 1. Unverified, cortado corrupts and HotSpot crashes

What happened: five crafted class files (code/ch09-verifier/craft.py), run with verification off
(`-Xverify:none` on both JVMs, `results/raw/ch09-run-std2.txt`). cortado ran ForgeMain to the end and changed
an Account's private balance from 100 to 1000000 through a forged reference; PeekMain returned the caller's
local variable 4242 from an empty operand stack (cortado's frames overlap, chapter 4); MixupMain printed 8, the
heap offset of an array; FalloffMain panicked on `code[pc]` one byte past the end of the code (exit 101).
HotSpot -Xint stopped ForgeMain with a fatal error, "illegal bytecode sequence - method not verified", printed
1413474552 for PeekMain and -2080297816 for MixupMain, and stopped FalloffMain with "unimplemented bytecode".

Cause: HotSpot's template interpreter generates each bytecode's code once per top-of-stack state and fills the
entries an instruction cannot take with a stub that stops the VM
(templateInterpreterGenerator.cpp:62-63, 305-335 at jdk-21+35). `ireturn` reached with a reference in the
top-of-stack register lands there. That dispatch is a partial type check by construction; it does not catch
Peek or Mixup. cortado's heap bounds check (chapter 5) keeps a forged reference inside the heap, and nothing
more.

## 2. HotSpot does not verify 70 classes of java.base, even when told to

What happened: with -XX:+BytecodeVerificationLocal, HotSpot's -Xlog:class+init logged "End class verification"
for 7,563 of java.base's 7,633 classes (`results/raw/ch09-verify-std2.txt`). The missing ones: Object, Class,
String, Throwable, and 66 classes of jdk.internal.reflect.

Cause: Verifier::is_eligible_for_verification (verifier.cpp:269-300) skips the four classes the VM needs before
it can verify anything, and every subclass of jdk.internal.reflect.MagicAccessorImpl, the JDK 1.4 reflection
implementation. cortado verifies all 7,633 with -Xverify:all; all pass.

## 3. HotSpot says "End class verification" for a class that failed

What happened: in -Xlog:class+init, Forge (which fails) gets both "Start class verification for: Forge" and
"End class verification for: Forge" (`results/raw/ch09-run-std2.txt`). cortado's first version printed the end
line only on success, so the two traces differed by one line.

Cause: HotSpot's Verifier::verify logs the end after the verifier returns, whatever it returned. cortado now does
the same.

## 4. The checks JVMS 4.10 lists outside the code are HotSpot load-time errors

What happened: a class that overrides a method its superclass later made final, and a class whose superclass
later became final. HotSpot throws IncompatibleClassChangeError while defining the class
("class Grown overrides final method Base.size()I", "class Heir cannot inherit from final class Sealed"),
from ClassFileParser (check_final_method_override, check_super_class_access), with a stack trace through its Java
class loader. While writing, a build of cortado without these checks ran both programs and printed 2 and true
(that run was not saved). cortado now checks both in `define`, with HotSpot's messages.

# War stories, chapter 11 (invokedynamic and method handles)

## 1. String concatenation reached the module system's boot loader

What happened: the first run of Concat (`"a" + x`) stopped in
`jdk.internal.loader.BootLoader.<clinit>` at the native `setBootLoaderUnnamedModule0`, called from
`ClassSpecializer$Factory.loadSpecies`, under `BoundMethodHandle.<clinit>`, under
`StringConcatFactory.newString`.

Cause: to find a BoundMethodHandle species class, `loadSpecies` first asks the JDK's boot loader object
(`BootLoader.loadClassOrNull`, ClassSpecializer.java:474 at jdk-21+35), whose initializer makes the boot
loader's unnamed module and hands it to the VM. In HotSpot that initializer has run long before, during
initPhase2. cortado has no module system before chapter 12, so the native does nothing; the lookup itself then
goes through `ClassLoader.findBootstrapClass`, which cortado implements. With those two, Concat printed `a42`
and spun 6 LambdaForm classes, as many as HotSpot.

## 2. The verifier could not find the lambda's own class

What happened: the first Lambda run threw `InternalError: java.lang.NoClassDefFoundError: Lambda$$Lambda`
from `ClassLoader.defineClass0`.

Cause: a lambda proxy is defined by the application loader's rules, so cortado verifies it (as HotSpot does:
BytecodeVerificationRemote). Its stack map frames name its own class by the name in its class file,
`Lambda$$Lambda`, and the verifier looked that name up through the class loader. A hidden class is in no
loader's table: no name finds it (JEP 371). The verifier now uses the hidden class itself for its own name,
and the constant pool resolution does the same (`load_from`), as HotSpot patches a hidden class's this_class
entry. HotSpot's internal name is `Lambda$$Lambda+0x...` (classFileParser.cpp:5842-5862), so that the package,
the part before the last `/`, stays the same; cortado copies that, and prints `/` outside the VM, as HotSpot.

## 3. Reflection.areNestMates

Next stop on Lambda: `Lookup.findConstructor` of the hidden class checks access with
`VerifyAccess.isMemberAccessible`, which asks `Reflection.areNestMates` for a private member. The native is
JVMS 5.4.4's nest test, which chapter 6 already had. Lambda then printed 42, with one hidden class, as HotSpot.

## 4. A failed bootstrap method ran twice

What happened: CondyFails (written by MakeCondy with ASM) loads a dynamic constant whose bootstrap method
prints a line and throws, twice. HotSpot printed `bootstrap broken runs` once; cortado twice.

Cause: JVMS 5.4.3: "subsequent attempts to resolve the reference always fail with the same error that was
thrown as a result of the initial resolution attempt". cortado cached only successes. HotSpot records the
error's class, message and cause (SystemDictionary::add_resolution_error, systemDictionary.cpp:1799) and
throws a new error from them (ConstantPool::throw_resolution_error, constantPool.cpp:857). cortado now does
the same for constants and call sites; the outputs match, cause included.

## 5. What does not work yet, and why

Streams (EnumMap through `getEnumConstantsShared`: reflection), Records (ObjectMethods.bootstrap asks for the
platform class loader, which builds the class path loaders), Formatted (DecimalFormatSymbols finds its locale
provider by reflection) and a method handle that binds an int (a BoundMethodHandle species that is not
pregenerated is spun and its constructor found by reflection): all four stop at chapter 12's reflection or
class loaders, after their call sites linked.

## 6. The JDK's linkage trace matches line for line

Not a failure: with `-Djava.lang.invoke.MethodHandle.TRACE_METHOD_LINKAGE=true` (cortado's launcher gained
`-D` for this) the JDK prints every link it makes, from Java. Lambda's 11 lines and Concat's 53 are identical
on both JVMs once the numbers in hidden class names are taken out. The same Java code made the same decisions,
so cortado's answers to MethodHandleNatives were the ones it expected.

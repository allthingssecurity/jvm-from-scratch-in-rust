# War stories, chapter 12 (reflection, modules and JNI)

## 1. String.format needed NIO, through the platform class loader

After reflection worked, `Formatted` stopped in `jdk.internal.loader.NativeLibraries.findBuiltinLib`, called from
`BootLoader.loadLibrary("nio")` in `sun.nio.fs.UnixNativeDispatcher.<clinit>`, 63 frames deep. HotSpot's own
`-Xlog:class+load` for the same program shows why: `sun.util.resources.cldr.provider.CLDRLocaleDataMetaInfo` comes
from `jrt:/jdk.localedata`, a module of the platform loader, and the platform loader is Java code that reads the
class's bytes out of `lib/modules` itself: `jdk.internal.jimage.ImageReader`, a `java.nio.file.Path` for the image
(so `sun.nio.fs`, libnio), `NativeImageBuffer.getNativeMap` (libjimage maps the file) and `ClassLoader.defineClass2`
with a ByteBuffer. HotSpot's `-Xlog:jni+resolve` for Formatted lists exactly those natives
(UnixNativeDispatcher.init, getcwd, NativeImageBuffer.getNativeMap, defineClass2).
Fix in cortado: `ClassLoader.findLoadedClass0` on the platform loader defines a class of a platform module from
lib/modules (cortado's Rust jimage reader) the first time the loader asks; the Java loader finds it "loaded" and
reads nothing. Evidence: results/raw/ch12-run-std2.txt (Formatted same on both). Cost: a semantic shortcut, stated
in the chapter.

## 2. The boot layer's module order changes from run to run, in HotSpot

modules.sh diffed `-Xlog:module+load` against `-Xtrace:module` and found 62 modules on both, in a different order.
Running HotSpot twice gives two different orders too (the second module defined was jdk.jconsole in one run,
java.xml in the next; ch12-run-std2.txt). `Module.defineModules` iterates `Configuration.modules()`, an immutable
`Set` whose iteration order is salted with `System.nanoTime()` at class initialization
(`ImmutableCollections.java:74-86` at jdk-21+35: `SALT32L = (int)((color * seed) >> 16)`, seed from
`CDS.getRandomSeedForDumping()` or nanoTime). With a CDS archive the archived module graph is reused instead. So
the comparison is of sorted lists: same modules, same locations.

## 3. The JDK's libzip.so needs HotSpot's libjvm.so

The experiment (-Xjni:jdk) first failed with `UnsatisfiedLinkError: .../lib/libzip.so: libjvm.so: cannot open shared
object file`. `ldd libzip.so` shows `libjvm.so => not found` (twice: libzip and libjava both depend on it). The JDK's
libraries call HotSpot's `JVM_*` functions directly; HotSpot's launcher has libjvm.so loaded before any of them.
cortado loads `lib/server/libjvm.so` with RTLD_GLOBAL first (its initializers run; none of its code is called), and
then CRC32.updateBytes0 binds and computes the same checksum (c5b37b7b) on both JVMs.

## 4. HotSpot's interpreter does not call libzip for CRC32

cortado through libzip took about 450 us per MB, HotSpot -Xint about 80. `-XX:+UnlockDiagnosticVMOptions
-XX:-UseCRC32Intrinsics` brings HotSpot to 401-420 us per MB: the template interpreter has a CRC32 intrinsic entry
(UseCRC32Intrinsics true by default, PrintFlagsFinal), so HotSpot's 80 us was not libzip at all. Like with like,
the two JVMs calling the same C function are within 10%.

## 5. JNI array copies were six times slower than HotSpot's

First JniCost: GetIntArrayElements on 4 MB took 9.4 ms in cortado, 1.5 ms in HotSpot; GetIntArrayRegion 16 ms. The
copy went byte by byte through `Heap::get::<u8>`, each with its bounds check. A `Heap::bytes`/`put_bytes` with one
check and `ptr::copy_nonoverlapping` brought Elements to 1.6 ms. Region was still 7.7 ms: it copied into a fresh
`vec![0; n]` and then into C's buffer, and the zeroed 4 MB Vec touched fresh pages each call. Copying straight from
the heap into C's buffer: 1.2 ms, HotSpot 1.1 ms.

## 6. Annotations need Proxy, Proxy needs two more natives

`dist.getAnnotation(Note.class)` builds the annotation object as a `java.lang.reflect.Proxy`, whose code reached
`AtomicLong.VMSupportsCS8` and `Class.getPermittedSubclasses0` (Proxy refuses sealed interfaces). Neither has
anything to do with annotations; both were one-line natives.

## 7. The launcher's error message is a resource bundle

With LauncherHelper loading the main class, `cortado Nope` stopped in NIO again: LauncherHelper.abort prints
`java.launcher.cls.error1` from the resource bundle `sun.launcher.resources.launcher`, looked up through the module
reader for java.base (ImageReader again). cortado keeps chapter 10's own two-line message for a missing main class.

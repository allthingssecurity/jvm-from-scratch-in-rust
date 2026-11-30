# Lab feasibility probe: A JVM from Scratch in Rust

Date 2026-11-30. Google Cloud us-central1-a, Ubuntu 24.04.5, kernel 7.0.0-1018-gcp on every VM.
Every number below comes from a `results/raw/probe-*.txt` file named next to it (first line of each file:
VM, machine type, kernel, date). Project id written as my-project, login name as user. Scripts are in
`code/ch00-probe/` and run on the VM from `~/code/ch00-probe` (copied there by `code/lab/push.sh`).

## Summary

| Item | Result |
|---|---|
| 1 Toolchain | **rustc/cargo 1.97.1** (noble-updates), **OpenJDK 21.0.13.1+2** (`openjdk-21-jdk-headless 21.0.13.1+2-1~24.04.1`, javac, javap, jlink, jimage, jcmd, jshell, jfr all present). `./setup-vm.sh`: **101 s on e2-standard-2, 448 s on e2-micro**. Ubuntu's hsdis package (`libhsdis0-fcml`) **does not work with JDK 21** (wrong entry point, prints hex); a Capstone hsdis built from the JDK 21 source in 3 s does (new `code/lab/inside-hsdis-setup.sh`, now part of `setup-vm.sh`). |
| 2 HotSpot startup | Hello on e2-standard-2: **51.7 ms default, 102.1 ms -Xshare:off, 45.9 ms -Xint, 86.5 ms -Xshare:off -Xint**. Classes loaded: 444 with CDS, **479 with -Xshare:off**. Hello's boot spins **no hidden classes and resolves no invokedynamic**, CDS on or off. Concat adds 86 classes and **6 LambdaForm hidden classes**; Lambda adds 65 and **one `$$Lambda` hidden class**. Natives: **139 registered through RegisterNatives + 61 linked by name** during Hello (-Xshare:off), saved in boot order. `-Xlog:startuptime` exists in 21 and gives 12 phases. |
| 3 lib/modules | 141,121,397 bytes, magic `0xCAFEDADA` little-endian, version 1.0, flags 0, **30,812 resources, none compressed**, 69 modules, **7,634 .class files in java.base**. A 162-line Python reader (no JDK code) finds Object.class through the jimage hash table; its bytes are identical to `jimage extract` (SHA-256 match), as is java.base's module-info.class. |
| 4 javap | `javap -v -p` over all 7,633 java.base classes in batches of 500: **82 s on e2-standard-2**, 230 MB / 4.7 M lines of output; one javap process per class costs 0.74 s (startup), so never do that. **774 s on the e2-micro.** |
| 5 PMU | **Only C4 exposes hardware counters**: `c4-standard-4 --performance-monitoring-unit=standard` gives cycles, instructions, branches, branch-misses, L1-dcache-load-misses (not LLC `cache-misses`, which needs `enhanced`, only on 144/288-vCPU C4). e2, n2 and c3 have no PMU driver (`software events only`); c3-standard-4 and n2-standard-4 refuse the flag. `perf record -g` on Java works everywhere (task-clock sampling without a PMU) with `-XX:+PreserveFramePointer` and `-XX:+DumpPerfMapAtExit` or `jcmd PID Compiler.perfmap`. |
| 6 Are We Fast Yet | Clones and compiles with javac 21 (all 14 Java benchmarks, MIT license with BSD/Wolczko parts). Table for C2, C1 and -Xint on e2-standard-2 below. |
| 7 Rust smoke test | `jit-smoke` (libc only, edition 2024, rust-version 1.97, resolver 3): RWX mmap allowed; W^X page with `mov eax, 42; ret` returns 42; SIGSEGV handler turns a null load into a return of -1 (**3.6-4.0 us per taken fault**, 2-3 ns per normal call). Clean release build **3.2 s on e2-standard-2, 5.5-12.4 s on e2-micro**; clippy `-D warnings` and `cargo fmt --check` clean. |
| 8 Memory | Hello's max RSS **29-40 MB on both machines** (e2-micro: 38.8 MB default); javac 75-83 MB. On the e2-micro HotSpot picks **SerialGC and a 240 MB max heap**; on e2-standard-2 G1 and 1984 MB. |
| 9 Flags, layout | PrintFlagsFinal saved for both VMs. Default GC **G1 on e2-standard-2** (server class), **Serial on the e2-micro**. Shenandoah and ZGC are in Ubuntu's build. `-XX:+PrintFieldLayout` is debug-build only; **JOL 0.17 works** (Point: 32 bytes, fields reordered). RWX mmap allowed under Ubuntu's default AppArmor. |

## 1. Toolchain (probe-toolchain.txt, probe-setup-times.txt, probe-hsdis*.txt)

- e2-standard-2: 2 vCPU `Intel(R) Xeon(R) CPU @ 2.20GHz` (family 6 model 79, Broadwell), AVX2, BMI2, no
  AVX-512, 7934 MB. The e2-micro got the same `Intel(R) Xeon(R) CPU @ 2.20GHz`. Google does not promise a
  CPU platform for e2 machines, so the JIT must check CPUID before using anything beyond SSE4.2/AVX2.
- Rust: `rustc 1.97.1 (8bab26f4f 2026-07-14)`, `cargo 1.97.1`, `rustfmt 1.9.0`, `clippy 0.1.97`, package
  `rustc-1.97 1.97.1+dfsg~24.04-0ubuntu1~24.04.1` (same as the TCP book).
- Java: `openjdk version "21.0.13.1" 2026-11-17`, `OpenJDK 64-Bit Server VM (build 21.0.13.1+2-1-24.04.1-Ubuntu,
  mixed mode, sharing)`, `javac 21.0.13.1`. `openjdk-21-jdk-headless` already contains javap, jlink, jimage,
  jcmd, jshell and jfr under `/usr/lib/jvm/java-21-openjdk-amd64/bin`; the non-headless `openjdk-21-jdk` only
  adds AWT/GUI bits and is not needed. `openjdk-21-source` (src.zip) and `openjdk-21-dbg` exist at the same
  version if a writer wants to read java.base sources or debug libjvm.so with symbols (not installed).
- Other tools: perf 7.0.14, gdb 15.1, strace 6.8, hyperfine 1.18.0, Python 3.12.3.
- `./free-vm.sh NAME [MACHINE]` + `./setup-vm.sh NAME`: **100.8 s on e2-standard-2, 447.9 s on e2-micro**
  (measured from the Mac, including the wait for SSH, both run at the same time).

### hsdis (HotSpot's disassembler plugin)

- `apt-cache search hsdis` finds one package, `libhsdis0-fcml 1.3.0-1.1build1` (FCML backend). It installs
  `/usr/lib/x86_64-linux-gnu/libhsdis.so.0`, which HotSpot never looks for: `-XX:+PrintAssembly` prints
  `[warning][os] Loading hsdis library failed` and raw hex (probe-hsdis.txt). With a symlink named
  `hsdis-amd64.so` on `LD_LIBRARY_PATH` the warning goes away but the output is still hex
  (probe-hsdis-fix.txt): the library exports only `decode_instructions`, and libjvm.so of JDK 21 asks for
  `decode_instructions_virtual` (probe-hsdis-capstone.txt shows both strings). **The Ubuntu package is useless
  with JDK 21.**
- Fix (probe-hsdis-capstone2.txt, probe-hsdis-setup.txt): build the JDK's own Capstone backend, two files
  (`src/utils/hsdis/hsdis.h`, 128 lines, and `capstone/hsdis-capstone.c`, 171 lines, from openjdk/jdk21u at
  tag `jdk-21.0.9-ga`, identical to master) against Ubuntu's `libcapstone-dev 4.0.2`:
  `gcc -O2 -shared -fPIC -I. -I/usr/include/capstone -DCAPSTONE_ARCH=CS_ARCH_X86 -DCAPSTONE_MODE=CS_MODE_64
  -o hsdis-amd64.so hsdis-capstone.c -lcapstone`, installed as
  `/usr/lib/jvm/java-21-openjdk-amd64/lib/server/hsdis-amd64.so`. Without the two `-D` flags it does not compile
  (`'CAPSTONE_ARCH' undeclared`); without `-I/usr/include/capstone`, `capstone.h: No such file`.
  New script `code/lab/inside-hsdis-setup.sh` does all of it: **2.9 s on jvm1** (libcapstone-dev already
  there), **42.2 s on a fresh e2-micro** (probe-hsdis-micro.txt). `setup-vm.sh` now runs it after
  `inside-vm-setup.sh`.
- Then this works with no environment variable (probe-hsdis-setup.txt, probe-hsdis-micro.txt):

```
$ java -XX:+UnlockDiagnosticVMOptions -XX:PrintAssemblyOptions=intel \
    -XX:CompileCommand=quiet -XX:CompileCommand=print,Hot::sum -cp . Hot
...
  0x00007bd7388923eb:   mov		r10d, dword ptr [r13 + 8]; implicit exception: dispatches to 0x00007bd73889251c
  0x00007bd7388923ef:   cmp		r10d, 0x2708        ;   {metadata({type array int})}
```

  `-XX:PrintAssemblyOptions=intel` gives Intel syntax (default AT&T). C2's code shows the implicit null check
  (`implicit exception: dispatches to`), safepoint polls (`{poll}`, `{poll_return}`) and uncommon traps
  (`UncommonTrapBlob`): good material for chapters 7, 15, 17 and 18.

## 2. HotSpot startup baselines, e2-standard-2 (probe-startup.txt, probe-boot.txt, probe-boot/)

Test programs in `code/ch00-probe/java/`: `Hello` (println), `Concat` (`"a" + x`, javac emits
`invokedynamic makeConcatWithConstants`), `Lambda` (`IntSupplier s = () -> x`, `invokedynamic getAsInt`).
`hyperfine -N --warmup 3 --runs 20` (script `hotspot-time.sh`), mean ± σ in ms:

| Program | default | -Xshare:off | -Xint | -Xshare:off -Xint |
|---|---|---|---|---|
| Hello | 51.7 ± 1.6 | 102.1 ± 4.1 | 45.9 ± 1.5 | 86.5 ± 3.7 |
| Concat | 71.5 ± 2.2 | 135.2 ± 4.7 | 58.8 ± 1.6 | 109.7 ± 4.0 |
| Lambda | 58.1 ± 0.8 | 120.0 ± 5.8 | 55.4 ± 2.5 | 101.4 ± 3.8 |
| Hello on e2-micro (probe-startup-micro.txt) | 52.7 ± 1.8 | 106.8 ± 3.4 | 49.1 ± 3.6 | 86.6 ± 3.4 |

- **-Xint is faster than the default for these tiny programs** (no compiler threads to start, nothing gets hot).
  CDS halves startup. The e2-micro is as fast as e2-standard-2 for runs this short (CPU burst credits).
- Classes loaded (`-Xlog:class+load:file=...`, script `hotspot-boot.sh`):

| Program | Xshare:on: classes (from CDS archive) | Xshare:off: classes (all from jrt:/java.base, plus the program) | hidden classes spun at run time |
|---|---|---|---|
| Hello | 444 (440) | **479** | **0** |
| Concat | 530 (520) | 565 | 6: `java.lang.invoke.LambdaForm$MH/0x...` (`source: __JVM_LookupDefineClass__`) |
| Lambda | 510 (504) | 544 | 1: `Lambda$$Lambda/0x0000000100000a08` (no LambdaForm spun) |

- **Hello's boot uses no invokedynamic and spins no classes, with or without CDS**:
  `-Xlog:methodhandles+indy=debug` logs 0 `resolve_invokedynamic` for Hello, 1 each for Concat and Lambda.
  Concat also loads 5 `BoundMethodHandle$Species_*` classes, which are pregenerated in lib/modules, not spun.
  Lambda spins no LambdaForm, most likely because the forms it needs are pregenerated in the image's
  `LambdaForm$Holder`, `DirectMethodHandle$Holder`, ... classes (not verified further). So chapter 10 can boot
  Hello with no method handle support; in chapter 11 cortado runs the same JDK code and will be asked to define
  the same hidden classes (`Lookup.defineHiddenClass` reaching the VM).
- Natives (`-Xlog:jni+resolve=debug:file=...`; `-verbose:jni` is the same tag in 21): during Hello with
  -Xshare:off, **139 methods registered by RegisterNatives** (Object 5, System 3, Class 30, VM 1, Thread 18,
  Unsafe 67, ScopedMemoryAccess 1, MethodHandleNatives 11, MethodHandle 2, ClassLoader 1: registered in bulk,
  not all called) and **61 natives linked by name** on first call (`Dynamic-linking native method ...`), from
  `java.lang.System.registerNatives`, `Class.registerNatives`, `jdk.internal.misc.VM.initialize`, ... to
  `java.io.FileOutputStream.writeBytes`. With CDS: 139 + 57. Concat 139 + 64, Lambda 139 + 65. The full list in
  order is `probe-boot/natives-Hello-off.txt` (200 lines; ` ... JNI` marks the 61 linked by name), raw logs
  `probe-boot/jni-*.txt`. Unified logging writes to stdout by default, so `2>&1 >/dev/null` loses it: always
  use `:file=`.
- `-Xlog:startuptime` exists in 21 (12 phases). Hello, -Xshare:off: Genesis 3.7 ms, Interpreter generation
  1.1 ms, **Initialize java.lang classes 18.2 ms**, Initialize java.lang.invoke classes 2.9 ms, **Initialize
  module system 36.0 ms**, Create VM 83.3 ms in all. Default (CDS): Genesis 15.3 ms (maps the archive),
  java.lang 6.0 ms, module system 5.6 ms, Create VM 36.8 ms.
- First classes loaded (-Xshare:off): Object, Serializable, Comparable, CharSequence, Constable, ConstantDesc,
  String, AnnotatedElement, GenericDeclaration, Type, TypeDescriptor, TypeDescriptor$OfField, Class, Cloneable,
  ClassLoader, System, Throwable, Error, Exception, RuntimeException, SecurityManager, ...
- HotSpot's ergonomic choices on e2-standard-2: G1, MaxHeapSize 1984 MB, InitialHeapSize 124 MB, compressed
  oops and class pointers on, tiered on, CICompilerCount 2.

## 3. lib/modules (probe-jimage.txt, javap header in probe-javap-header.txt)

- `/usr/lib/jvm/java-21-openjdk-amd64/lib/modules`, **141,121,397 bytes**. First bytes
  `dada feca 0000 0100 0000 0000 5c78 0000 5c78 0000 ...`: magic 0xCAFEDADA in **little-endian** (the file is
  in the build machine's byte order), version major 1 minor 0, flags 0, resource count 30,812 (0x785c), table
  length 30,812, locations 636,281 bytes, strings 681,729 bytes; index 1,564,534 bytes, then the resources.
  `jimage info` prints the same numbers.
- **Nothing is compressed**: `jimage list --verbose` shows `Compressed 0` (Object.class: offset 580141, size
  2487), and the Python reader counts `compressed 0 of 30812 resources`. Ubuntu's JDK image was linked without
  `--compress`, so cortado's jimage crate needs no decompressor (the reader still recognises the 0xCAFEFAFA
  header and handles "zip", in case a reader's JDK was built differently).
- 69 modules; **7,634 .class files in java.base** (jimage list, the Python reader and `jimage extract` agree;
  7,633 plus module-info). Contents 139.6 MB in all; java.base extracted is 48 MB.
- `code/ch00-probe/jimage_read.py` (162 lines, Python standard library only): parses the header, the redirect
  and offsets tables, the location attribute stream (`kind << 3 | (length - 1)`, big-endian values, kinds
  MODULE, PARENT, BASE, EXTENSION, OFFSET, COMPRESSED, UNCOMPRESSED), the strings, and looks names up with the
  JDK's hash (FNV-style, multiplier 0x01000193, masked to 31 bits; `redirect < 0` is a direct index, `> 0` a
  seed for a second hash). It reads the whole file (0.52 s, 150 MB RSS on jvm1). Results:
  `/java.base/java/lang/Object.class: {'MODULE': 7, 'PARENT': 1579, 'BASE': 2564, 'EXTENSION': 1, 'OFFSET':
  580141, 'UNCOMPRESSED': 2487}`, `first bytes ca fe ba be 00 00 00 41` (class file version 65 = Java 21);
  `cmp` against `jimage extract`: **identical** (SHA-256 10cc90d1...); module-info.class (12,545 bytes) also
  identical. `javap` reads both; `module java.base@21.0.13.1 { exports java.io; ...`.
- Resource names have the form `/module/parent/base.extension`; there are also 2,283 entries under
  `/packages/...` and `/modules/...` (the package-to-module map the JDK's jrt filesystem uses), which the boot
  class loader can use to find the module of a package.

## 4. javap over java.base (probe-javap.txt, probe-javap-micro.txt)

- `javap -v -p` on Object works from an extracted file and through jrt (`javap --module java.base -v
  java.lang.Object`). The first lines differ: `Classfile jrt:/java.base/java/lang/Object.class` and `Last
  modified Nov 18, 2026` (image date) against the file path and the extraction date. cjavap's diff in chapter 3
  must skip those two lines or print the same.
- All 7,633 classes (module-info excluded), `xargs -n 500 javap -v -p`: **82.5 s wall, 147 MB max RSS** on
  e2-standard-2, 230,042,508 bytes / 4,708,646 lines of output. Through jrt (`--module java.base`, binary
  names): 80.4 s, same line count. One javap process per class: 36.95 s for the first 50 classes (0.74 s each,
  JVM startup), which would be about 95 minutes for java.base: batch it.
- e2-micro (probe-javap-micro.txt): the same batches take **774 s** (9.4x slower; the CPU credits run out),
  through jrt 797 s, 97 MB max RSS; one javap per class 3.6 s. The Python jimage reader: 1.99 s, 150 MB.
  A full-java.base diff belongs on e2-standard-2; on the e2-micro a chapter should diff a sample (java.lang).
- (The `/usr/bin/time` lines in probe-javap.txt print above the `---` headings they belong to: stderr and
  stdout arrive through SSH unordered.)

## 5. Performance counters (probe-pmu-*.txt, probe-pmu-create.txt, probe-perf-java-*.txt)

The current gcloud flag (`gcloud compute instances create --help`, SDK 594.0.1) is
**`--performance-monitoring-unit=architectural|standard|enhanced`**. Google's PMU page lists C4, C4A, M4 and A4X
only; `enhanced` (LLC events) only on 144- and 288-vCPU C4 and some M4. No extra cost for the PMU.

| Machine (spot unless noted) | Flag | Create | dmesg | perf stat cycles/instructions |
|---|---|---|---|---|
| e2-standard-2 (jvm1, on demand) | none | ok | `unsupported CPU family 6 model 79 no PMU driver, software events only` | `<not supported>` |
| n2-standard-4 | none | ok | `... model 85 no PMU driver, software events only` | `<not supported>` |
| n2-standard-4 | standard | **refused**: `PerformanceMonitoringUnit is not supported for n2-standard-4 on API version v1` | | |
| c3-standard-4 | none | ok | `... model 143 no PMU driver, software events only` | `<not supported>` |
| c3-standard-4 | standard | **refused** (same message) | | |
| **c4-standard-4** | **standard** | ok (needs a Hyperdisk boot disk) | `Performance Events: Sapphire Rapids events, full-width counters, Intel PMU driver.` (CPU `INTEL(R) XEON(R) PLATINUM 8581C`) | **works** |

- c4-standard-4, `sudo perf stat` on a 2 s busy loop: `6183209285 cycles`, `29483026044 instructions`,
  `5160326487 branches`, `61511 branch-misses`, `<not supported> cache-misses` (LLC needs `enhanced`);
  `L1-dcache-load-misses` works.
- `perf_event_paranoid` is **4** on Ubuntu's GCP kernel: a normal user gets nothing until
  `sudo sysctl kernel.perf_event_paranoid=1` (perf-java.sh does that; it does not survive a reboot).
- `free-vm.sh` set pd-balanced for c4, which C4 does not accept; it now picks `hyperdisk-balanced` for c4, c4a,
  c4d and n4 (pd-balanced stays for c3).
- perf on Java (`perf-java.sh`, program `Hot`): `jcmd PID Compiler.perfmap` writes `/tmp/perf-PID.map`
  (311 entries, `Command executed successfully`); `perf record -g -- java -XX:+PreserveFramePointer
  -XX:+UnlockDiagnosticVMOptions -XX:+DumpPerfMapAtExit ...` then `perf report` names compiled Java methods:
  `95.22% [.] void Hot.main(java.lang.String[])`, `0.37% [.] int Hot.sum(int[])` on c4 (event
  `cpu/cycles/P`); on e2 and n2 the same works with event `task-clock:ppp` (98.62% Hot.main on jvm1). So
  profiles work on every machine; counts of cycles and instructions need a C4.
- c4-standard-4, `perf stat` of `Hot 20000`: -Xint 801 M cycles / 1,725 M instructions (260 ms); C1 only
  (`-XX:TieredStopAtLevel=1`) 117 M / 275 M (39 ms); C2 only (`-XX:-TieredCompilation`) 173 M / 238 M (57 ms).
  The kind of table chapters 16-18 will show for cortado.

## 6. Are We Fast Yet (probe-awfy.txt, script awfy.sh)

- github.com/smarr/are-we-fast-yet at commit 23a67e7 (2026-11-29). `benchmarks/Java/src`: Harness, Run,
  Benchmark, som/ and 14 benchmarks. `javac -d /tmp/awfy benchmarks/Java/src/*.java benchmarks/Java/src/*/*.java`:
  3.4 s (no ant needed). License (LICENSE.md): the harness and most benchmarks MIT (SOM headers); Richards and
  DeltaBlue derived from Mario Wolczko's Smalltalk sources (his own terms, linked); NBody/Mandelbrot from the
  Computer Language Benchmarks Game, revised BSD. Fine to use and to quote results; do not copy the sources into
  the book's repository without the license file.
- `java -cp . Harness NAME OUTER INNER`; INNER is the suite's own value from rebench.conf. It is a repeat count
  for some benchmarks and **the problem size for CD, Havlak, Mandelbrot and NBody, which only verify for known
  sizes** (first attempt with 1/20 of INNER under -Xint failed with `Benchmark failed with incorrect result`).
- Harness itself uses a lambda (`() -> new Bounce()`) and string concatenation, so **cortado needs chapter 11
  (invokedynamic) before it can run AWFY unchanged**, or a harness of our own.
- e2-standard-2, ms per outer iteration, cold = first, warm = median of the last 10 of 40 (Xint: 3 iterations):

| Benchmark (INNER) | C2 cold | C2 warm | C1 cold | C1 warm | Xint | Xint / C1 warm | Xint / C2 warm |
|---|---|---|---|---|---|---|---|
| DeltaBlue (12000) | 378.9 | 23.4 | 164.6 | 65.1 | 669.1 | 10 | 29 |
| Richards (100) | 252.3 | 122.7 | 220.9 | 194.9 | 3963.5 | 20 | 32 |
| Json (100) | 482.3 | 130.0 | 354.8 | 264.9 | 3773.5 | 14 | 29 |
| CD (250) | 460.4 | 69.4 | 250.3 | 152.6 | 1515.2 | 10 | 22 |
| Havlak (1500) | 842.4 | 78.5 | 515.0 | 379.6 | 3068.5 | 8 | 39 |
| Bounce (1500) | 73.9 | 27.8 | 103.6 | 92.6 | 732.9 | 8 | 26 |
| List (1500) | 51.0 | 38.2 | 51.3 | 49.5 | 1732.1 | 35 | 45 |
| Mandelbrot (500) | 92.9 | 186.6 | 152.7 | 129.5 | 781.3 | 6 | 4 |
| NBody (250000) | 96.9 | 57.5 | 102.3 | 68.0 | 2815.6 | 41 | 49 |
| Permute (1000) | 66.5 | 39.0 | 52.1 | 51.4 | 817.0 | 16 | 21 |
| Queens (1000) | 64.4 | 35.7 | 65.5 | 66.7 | 610.7 | 9 | 17 |
| Sieve (3000) | 113.4 | 57.9 | 90.9 | 80.1 | 929.3 | 12 | 16 |
| Storage (1000) | 217.7 | 113.2 | 339.9 | 272.9 | 1904.0 | 7 | 17 |
| Towers (600) | 127.0 | 44.3 | 78.7 | 75.1 | 1274.7 | 17 | 29 |

- The interpreter is 4-49x slower than C2 warm and 6-41x slower than C1. One surprise: **Mandelbrot under C2
  gets slower after warm-up** (92.9 ms first iteration, 186.6 ms median of the last 10; C1 129.5 ms). Worth a
  look with `-XX:+PrintCompilation` before chapter 18 uses it. The whole run (14 benchmarks x 3 modes) takes
  211 s; a run of this table is cheap enough to repeat per chapter.

## 7. Rust smoke test (probe-rust-micro.txt, probe-rust-std2.txt)

`code/ch00-probe/` is a workspace (`resolver = "3"`, `rust-version = "1.97"`, edition 2024, `libc = "0.2"`
resolved to **libc 0.2.191**, Cargo.lock committed, rustfmt `max_width = 80`) with one member, `jit-smoke`
(137 lines, every `unsafe` block with a `// SAFETY:` comment):

```
rwx mmap: allowed
generated code returned 42
load(&7) = 7
load(null) = -1
faults handled: 100001, 3609 ns per fault
non-null loads: sum 700000, 2 ns per call
```

- W^X: bytes written to an RW page, `mprotect` to RX, called through `transmute::<*mut u8, extern "C" fn() ->
  i32>`. A PROT_READ|WRITE|EXEC mapping is also allowed on Ubuntu 24.04 (no SELinux `execmem` policy).
- Implicit null check: `mov eax, [rdi]; ret` with rdi = 0 faults; the SA_SIGINFO handler checks that RIP is the
  load and `si_addr < 4096`, sets `uc_mcontext.gregs[REG_RIP]` to a stub `mov eax, -1; ret`, and the call
  returns -1. **A taken implicit null check costs about 3.6 us (e2-standard-2) to 4.0 us (e2-micro)**, three
  orders of magnitude more than the 2-3 ns of a normal call: the reason HotSpot recompiles code whose null
  checks fire often with explicit checks.
- Builds (clean, release): e2-standard-2 **3.19 s**, 271 MB max RSS; e2-micro **12.38 s** first time, **5.52 s**
  the second (252 MB). Debug 2.9 s / 4.5 s. `cargo clippy --release -- -D warnings` 2.2 s / 2.8 s, clean on the
  first try; `cargo fmt --check` clean after one rustfmt change. `cargo fetch` with an empty registry 0.6-0.8 s
  (4.6 s the very first time on the e2-micro).

## 8. Memory (probe-memory-micro.txt, probe-memory-std2.txt)

Max RSS of `java ... Hello` (`/usr/bin/time -v`, worst of 3):

| Flags | e2-micro (953 MB RAM + 2 GB swap) | e2-standard-2 (7934 MB) |
|---|---|---|
| default | 38,772 KB | 40,124 KB |
| -Xshare:off | 32,776 KB | 34,788 KB |
| -Xint | 36,236 KB | 37,364 KB |
| -Xshare:off -Xint | 29,424 KB | 30,828 KB |
| -XX:+UseSerialGC -Xmx64m | 38,744 KB | 38,496 KB |
| javac Hello.java | 75,324 KB, 0.99 s | 82,672 KB, 1.01 s |

- RSS is lower with -Xshare:off because the mapped CDS archive counts as resident.
- HotSpot's ergonomics on the e2-micro: **UseSerialGC true, MaxHeapSize 240 MB** (a machine with less than
  2 CPUs or 1792 MB is not "server class"); on e2-standard-2 G1 and 1984 MB. Chapter 13 compares against Serial,
  so on e2-standard-2 it must say `-XX:+UseSerialGC` explicitly.
- Hello needs under 40 MB, a full java.base javap 147 MB, the Python jimage reader 150 MB, a small cargo build
  250-270 MB. All fit on the e2-micro with its 2 GB swap. Memory is not what limits the free VM; CPU is.

## 9. Flags, collectors, object layout, AppArmor (probe-layout.txt, probe-flags-final*.txt)

Items left by research/facts.md section 7.

- `java -XX:+PrintFlagsFinal -version` saved for both machines: `probe-flags-final.txt` (e2-standard-2, 533
  flags) and `probe-flags-final-micro.txt` (e2-micro).
- **Default GC: G1 on e2-standard-2, Serial on the e2-micro.** `-Xlog:gc` prints `Using G1` on jvm1 and
  `Using Serial` on jvm-micro. This contradicts the prediction "Serial on both": e2-standard-2 has 2 CPUs and
  7.9 GB, which is enough for HotSpot's server-class test (at least 2 processors and about 1792 MB); the
  e2-micro has 2 vCPUs but only 953 MB. Chapters 13-14 must pass `-XX:+UseSerialGC` explicitly when they
  compare against Serial on e2-standard-2.
- **Ubuntu's build includes Shenandoah** (`-XX:+UseShenandoahGC` prints `Using Shenandoah`), and ZGC, Parallel
  and Serial: all four start.
- **`-XX:+PrintFieldLayout` does not work** in Ubuntu's release build, with or without
  `-XX:+UnlockDiagnosticVMOptions`: `Error: VM option 'PrintFieldLayout' is notproduct and is available only in
  debug version of VM.`
- **JOL works**: `jol-cli-0.17-full.jar` (latest release on Maven Central, 212,386 bytes, SHA-256
  ea8cf31b...cd12) downloaded with curl into `~/jol` on jvm1. `java -jar jol-cli-0.17-full.jar internals -cp .
  Point` (class `code/ch00-probe/java/Point.java`: `byte tag; int x; long id; Object next; boolean seen;`):
  mark word 8 bytes at 0, compressed class pointer 4 bytes at 8, then `int x` at 12 (fills the gap after the
  header), `long id` 16, `byte tag` 24, `boolean seen` 25, 2-byte gap, `Object next` 28 (compressed reference,
  4 bytes); **instance size 32 bytes**. `java.lang.String`: hash 12, coder 16, hashIsZero 17, value 20,
  24 bytes. HotSpot reorders fields (largest first, small ones into gaps), unlike declaration order: a good
  picture for chapter 5.
- **RWX mmap under AppArmor**: AppArmor is loaded (125 profiles, 26 enforcing,
  `apparmor_restrict_unprivileged_userns=1`), and an unconfined process (our binary, any program the reader runs
  from a shell) gets a PROT_READ|WRITE|EXEC anonymous mapping: `rwx mmap: allowed` on both VMs (section 7).
  cortado can use W^X anyway; nothing forces it.
- Hidden or lambda classes before main in the `-Xshare:off` Hello boot: **none** (section 2: 0 hidden classes,
  0 `resolve_invokedynamic`). Chapter 10 does not need invokedynamic; chapter 11 does, for any program that
  concatenates strings or uses a lambda (and for the AWFY harness).

## Recommended lab design

| Chapters | VM | Why |
|---|---|---|
| 1 (HotSpot startup, class+load, startuptime) | e2-standard-2 for the numbers; every command also runs on the e2-micro | startup runs are short enough that the e2-micro times are the same (Hello 52.7 vs 51.7 ms), but published tables come from one machine |
| 2-9 (lab, class files, interpreter, objects, invoke, exceptions, loading, verifier) | **free e2-micro** (`free-vm.sh` + `setup-vm.sh`, 448 s) | small Rust builds take seconds, HotSpot fits in 40 MB; chapter 3's full javap diff over java.base takes 13 min there against 82 s (section 4), so the full run is an e2-standard-2 step; chapter 4's fib(30) against `-Xint` must be timed on e2-standard-2 |
| 10-12 (booting java.base, indy, JNI) | e2-micro for correctness; e2-standard-2 for boot times against `-Xshare:off -Xint` (86.5 ms) | measuring needs a machine with steady CPU |
| 13-15 (GC, threads) | e2-standard-2 (2 vCPU, steady); a larger e2 or n2 if chapter 15 wants more than 2 threads in parallel | GC pause tables against Serial/Parallel/G1; jcstress-style tests need 2+ real cores |
| 16-18 (template JIT, optimizing JIT) | build and correctness on e2-standard-2; **counters on a spot `c4-standard-4 --performance-monitoring-unit=standard`** (`./free-vm.sh jvm-pmu c4-standard-4 --performance-monitoring-unit=standard --provisioning-model=SPOT --instance-termination-action=DELETE`), deleted after each session | only C4 has a PMU; e2/n2/c3 give only task-clock sampling; hsdis for HotSpot's code works everywhere after `inside-hsdis-setup.sh` |
| 19-20 (testing, real programs, totals) | e2-standard-2 (e2-micro for fuzzing runs that may take long) | |

Exact flags the chapters can quote:
- Startup: `java -Xshare:off -Xint -Xlog:class+load:file=cl.txt -Xlog:jni+resolve=debug:file=jni.txt
  -Xlog:startuptime -cp . Hello`; indy: `-Xlog:methodhandles+indy=debug`.
- JIT: `-XX:+PrintCompilation`, `-XX:TieredStopAtLevel=1` (C1 only), `-XX:-TieredCompilation` (C2 only),
  `-XX:+UnlockDiagnosticVMOptions -XX:PrintAssemblyOptions=intel -XX:CompileCommand=print,Class::method`.
- perf: `sudo sysctl kernel.perf_event_paranoid=1`, `java -XX:+PreserveFramePointer
  -XX:+UnlockDiagnosticVMOptions -XX:+DumpPerfMapAtExit ...` or `jcmd PID Compiler.perfmap`.

Toolchain for the book: Ubuntu's rustc/cargo 1.97 and openjdk-21-jdk-headless only; no rustup, no other JDK.

## Surprises

1. Ubuntu's `libhsdis0-fcml` loads (after a rename) but cannot decode for JDK 21; the JDK's own Capstone
   hsdis is a 3-second build.
2. -Xint starts Hello faster than the default JIT configuration (45.9 vs 51.7 ms).
3. Hello's boot (CDS on or off) involves no invokedynamic and spins no hidden class; one `"a" + x` adds 86
   classes and 6 LambdaForm classes, and makes Concat 33 ms slower with -Xshare:off.
4. Only C4 machines expose a PMU on Google Cloud; c3 and n2 refuse the flag.
5. Unified logging goes to stdout, so `-verbose:jni 2>&1 >/dev/null | grep` finds nothing; use `:file=`.
6. lib/modules is uncompressed on Ubuntu: a jimage reader is a hash table and an `mmap`.
7. A taken implicit null check costs about 3.6 us, against 2 ns for a load.
8. C2 makes AWFY Mandelbrot slower after warm-up than its first iteration (and slower than C1).

## Costs

jvm1 (e2-standard-2, on demand, kept running) from about 13:29 UTC; jvm-micro (e2-micro, free tier) 13:29-14:31
UTC; spot c4-standard-4, n2-standard-4 and c3-standard-4 for about 6 minutes each (13:51-13:57 UTC). Disks:
30 GB pd-standard for jvm1, jvm-micro and the n2, 30 GB pd-balanced (c3) and hyperdisk-balanced (c4) for
minutes. About 1 hour of e2-standard-2 at ~$0.067/h, 0.3 spot-hours at a few cents an hour, cents for disks
and package downloads: **about $0.10 for the probe**, far under the $3 budget. jvm1 keeps costing about
$0.067/h (about $1.60/day) plus about $1.20/month for its disk while it exists.

## Resources created and deleted

- jvm1 (e2-standard-2, us-central1-a, 30 GB pd-standard): **kept running** (writing VM).
- jvm-micro (e2-micro): deleted. The reader's chapters do not need it kept: `free-vm.sh` + `setup-vm.sh`
  recreate it in 448 s.
- jvm-c4pmu (c4-standard-4 spot, PMU standard), jvm-n2 (n2-standard-4 spot), jvm-c3 (c3-standard-4 spot):
  deleted. Requests jvm-c3pmu/jvm-c3x (c3 + PMU flag) and jvm-n2pmu/jvm-n2x (n2 + PMU flag) were refused by the
  API, nothing created.
- End state (probe-end-state.txt, 14:31 UTC): `gcloud compute instances list` shows only
  `jvm1  us-central1-a  e2-standard-2 ... RUNNING`; `gcloud compute disks list` only
  `jvm1  us-central1-a  zone  30  pd-standard  READY`.

## State of jvm1 (the writing VM)

- Ubuntu 24.04.5, kernel 7.0.0-1018-gcp, 2 GB `/swapfile`, 7.4 GB of 29 GB disk used.
- From `inside-vm-setup.sh`: build-essential, pkg-config, git, rustc/cargo/rustfmt/clippy 1.97 (symlinked into
  `/usr/local/bin`), openjdk-21-jdk-headless 21.0.13.1+2-1~24.04.1, gdb, strace, ltrace, binutils, jq, python3,
  hyperfine 1.18.0, time, linux-tools-common + linux-tools-7.0.0-1018-gcp (perf 7.0.14).
- From `inside-hsdis-setup.sh`: libcapstone-dev 4.0.2, `~/hsdis-src/`, and
  `/usr/lib/jvm/java-21-openjdk-amd64/lib/server/hsdis-amd64.so`. (`libhsdis0-fcml` was installed for the test
  and removed again.)
- `~/jol/jol-cli-0.17-full.jar`, `~/code/ch00-probe` (this probe), `~/are-we-fast-yet` (commit 23a67e7, compiled classes in `/tmp/awfy`,
  gone after a reboot), `~/.cargo/registry` with libc 0.2.191.
- `kernel.perf_event_paranoid=1` and `kernel.kptr_restrict=0` set by perf-java.sh (not persistent; back to 4
  and 1 after a reboot). It has no PMU (e2).

## Files

- `code/lab/`: `free-vm.sh` (example now a C4 with a PMU; hyperdisk-balanced for c4/c4a/c4d/n4),
  `setup-vm.sh` (comment; also runs hsdis setup), `push.sh` (no `target-ebpf` exclude), new
  `inside-hsdis-setup.sh`. `inside-vm-setup.sh`, `record.sh`, `on.sh`, `locked.sh`, `copy-to.sh`, `wait.sh`,
  `down.sh`, `resize.sh`, `env.sh` checked: nothing TCP-specific left. `record.sh` replaces the project id
  and both spellings of the login name (the VM's home directory is `/home/<login>`, printed as `/home/user`).
- `code/ch00-probe/`: `Cargo.toml`, `Cargo.lock`, `rustfmt.toml`, `jit-smoke/`, `jimage_read.py`,
  `java/{Hello,Concat,Lambda,Hot,Point}.java`, `layout.sh`, `toolchain.sh`, `hsdis.sh`, `hotspot-time.sh`, `hotspot-boot.sh`,
  `jimage.sh`, `javap-all.sh`, `memory.sh`, `perf-pmu.sh`, `perf-java.sh`, `awfy.sh`.
- `results/raw/`: `probe-*.txt` and `probe-boot/` (class-load, hidden-class, JNI and indy logs, natives list).

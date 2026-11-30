# War stories, chapter 1

## 1. HotSpot segfaults on purpose in every startup

What happened: `strace -f -e trace=none -e signal=SIGSEGV java ... Empty` on jvm1 shows one
`SIGSEGV {si_signo=SIGSEGV, si_code=SEGV_MAPERR, si_addr=NULL}` per run, with the default flags, with
`-Xint` and with `-Xshare:off` (exploration run; the recorded one is in ch01-beforemain.txt).

Evidence: gdb (`handle SIGSEGV stop nopass`) stops in thread 2 at `mov (%rsi),%eax` with `rsi = 0`; frame #5 is
`VM_Version::get_processor_features()` in libjvm.so (ch01-beforemain.txt).

Cause, from the source at jdk-21+35: `hotspot/cpu/x86/vm_version_x86.cpp:402-406` and 492-497 generate a load
through a null pointer while probing the CPU, to check that the kernel restores the upper YMM/ZMM register bits
after a signal; `hotspot/os_cpu/linux_x86/os_linux_x86.cpp:247-250` recognizes the address and resumes after the
load. Thread 2 is the launcher's JavaMain thread (`ContinueInNewThread`, libjli/java.c:2299). Used in section 1.7.

## 2. The CDS archive's relocation is a sixth of Hello

What happened: with CDS, the Genesis phase takes 13.9 ms (median of 5), against 1.2 ms without CDS
(ch01-phases.txt). Genesis is where the archive is mapped.

Evidence: `-Xlog:cds,cds+reloc=debug` shows "ArchiveRelocationMode == 1: always map archive(s) at an alternative
address", then "runtime archive relocation start" at 0.004-0.005 s and "done" at 0.015-0.018 s (ch01-cds.txt,
ch01-run.txt). With the diagnostic `-XX:ArchiveRelocationMode=0` Genesis is 2.9 ms, Create VM 25.5 ms instead of
33.6 ms, and Hello's wall clock 42.5 ± 2.7 ms instead of 50.7 ± 2.1 ms (40.3 vs 47.9 in an earlier run).

Cause: `ArchiveRelocationMode` defaults to 1 in JDK 21 (`hotspot/share/cds/cds_globals.hpp:91`); a product build
deliberately refuses the archive's requested address (`metaspaceShared.cpp:1017-1022`) and then patches every
pointer in the archive (`filemap.cpp:1890-1924`). JDK-8341334 (JDK 24) parallelizes the relocation. Used in
section 1.4.

## 3. -Xint shortens the module system phase

What happened: without CDS, "Initialize module system" takes 34.7 ms with the JIT and 22.9 ms with `-Xint`
(medians of 5, ch01-phases.txt); java.lang classes take the same (17.9 vs 17.7 ms).

Cause: not proven. Likely the tiered interpreter's invocation and backedge counters and calls into the
compilation policy, which `-Xint` does not have. Left as a side note in section 1.3, to be measured in chapter 16.

## 4. The JIT does almost nothing for a program that does nothing

`-XX:+PrintCompilation` on Empty prints three compilations (a native wrapper, `Object::<init>`,
`String::coder`), yet HotSpot starts two compiler threads and generates compiler stubs (0.9-2.8 ms). `-Xint`
starts Hello in 41.5 ms against 48.7 ms (ch01-time.txt, ch01-beforemain.txt). Used in sections 1.1 and 1.7.

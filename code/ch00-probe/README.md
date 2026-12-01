# The lab probe

Before chapter 2 was written, these scripts checked what the lab can do: the Rust and Java packages Ubuntu 24.04
has, whether HotSpot's `-XX:+PrintAssembly` works with Ubuntu's hsdis (it does not), how long HotSpot takes to
boot, the format of `lib/modules`, `javap` over all of java.base, which Google Cloud machines expose hardware
counters (only C4), Are We Fast Yet under HotSpot, and `jit-smoke`, a libc-only Rust program that runs machine
code it wrote and recovers from a fault it caused. The findings are in `results/raw/probe-REPORT.md`. No chapter
needs you to rerun them.

**VM:** any lab VM; the probe used e2-standard-2 (jvm1), an e2-micro, and n2, c3 and c4 machines for the counters.

## Run it

On your machine, in `code/lab/`:

```
$ ./push.sh jvm1 ch00-probe
$ ./on.sh jvm1
```

On the VM, one script at a time, as each script's usage line says:

```
$ cd ~/code/ch00-probe
$ sh toolchain.sh
$ sh hotspot-time.sh OUTDIR
$ sh hotspot-boot.sh OUTDIR
$ sh jimage.sh
$ sh javap-all.sh
$ sh perf-pmu.sh
$ sh memory.sh
$ cargo build --release
```

`cargo build --release` builds `jit-smoke` (`target/release/jit-smoke`). `javap-all.sh` uses the classes
`jimage.sh` extracted, and `hsdis.sh` tests Ubuntu's `libhsdis0-fcml` package, which you install first. `awfy.sh`,
`layout.sh` and `perf-java.sh` cover the rest of the report.

## What you should see

`jit-smoke` prints `rwx mmap: allowed`, `generated code returned 42`, `load(null) = -1` and about 3.6 µs per
handled fault (`results/raw/probe-rust-std2.txt`). `perf-pmu.sh` finds the kernel's `no PMU driver, software
events only` on e2, n2 and c3 machines, and `Intel PMU driver` on a c4-standard-4 created with
`--performance-monitoring-unit=standard`.

Compare with `results/raw/probe-*.txt`; the summary table is at the top of `probe-REPORT.md`.

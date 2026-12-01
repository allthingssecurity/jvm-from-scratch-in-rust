# Chapter 17: An optimizing JIT: IR, inlining, deoptimization

cortado's second compiler owns its frame. It builds a graph of the method in SSA form, inlines small methods, uses
class hierarchy analysis, deoptimizes back to the interpreter when an assumption breaks, and enters loops already
running through on-stack replacement, all safe while other threads run the same code. Values still live in
memory slots; registers are chapter 18's. New flag: `-Xjit:opt`.

**VM:** an e2-standard-2 (jvm2). Of the two stress modes, the first ran on jvm1 and the second on chapter 18's C4.

## Run it

In `code/lab/` of tag `ch17` on your machine; from `cd` on, on the VM:

```
$ ./push.sh jvm2
$ ./on.sh jvm2
$ cd ~/code/ch17-opt-jit && ./build.sh && ./run.sh
$ ./bench.sh
$ ./threads.sh 5
$ ./warstories.sh
$ nohup ./longjobs.sh > out/longjobs.log 2>&1 &
$ nohup ./stressjobs.sh > out/stressjobs.log 2>&1 &
```

The whole of `code/` is pushed because `compile.sh` (which `build.sh` runs) compiles the programs of chapters 10
to 16 for the difftest. `build.sh` also runs clippy and `cargo fmt --check`. `run.sh` includes
`traces.sh ir|hierarchy|retype|deopt|osr`. Run the two background jobs one after the other: each takes the VM's
CPUs. They write `out/log/difftest.txt` and `out/log/stress.txt`.

## What you should see

```
== this chapter's programs on both JVMs
same      Sum: 1 lines, exit status 0
...
same: 6, different: 0
...
threads: 30 runs, 0 different
...
JIT -Xjit:opt,threshold=0,sync : same 117, different 0
```

`longjobs.sh` adds `noinline` and `-Xjit:opt`, 117 the same each; `stressjobs.sh` gives `same 95, different 0`
in both modes. `threads.sh 5`: `threads: 150 runs, 0 different`. `bench.sh`: fib(30) once warm in 31.9 to 33.2
ms per round optimized, 63.0 to 65.2 ms with templates, 5.2 ms on C2; Count 0.411 s with OSR against 3.580 s with
the template JIT.

## Results to compare with, and time

`results/raw/ch17-build-std2.txt`, `ch17-run-std2.txt` (and `ch17-ir-std2.txt`, `ch17-hierarchy-std2.txt`,
`ch17-retype-std2.txt`, `ch17-deopt-std2.txt`, `ch17-osr-std2.txt` for the traces), `ch17-bench-std2.txt`,
`ch17-threads-std2.txt`, `ch17-warstories-std2.txt`, `ch17-difftest-std2.txt`, `ch17-stress-std2.txt` (first mode,
jvm1), `ch17-stress-c4.txt` (second mode, on the C4), `ch17-compare-std2.txt`.
`ch17-build-std2.txt` is an incremental build (16.3 s); from nothing, the release build alone took 58.8 s on a
fresh e2-standard-2 (`results/verify/ch17-build-jvmv-std.txt`). The long jobs' times are not recorded.

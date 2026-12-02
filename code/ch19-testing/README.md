# Chapter 19: Testing a JVM

Four tools feed cortado inputs nobody wrote. `cfuzz`, a coverage-guided fuzzer built with LLVM's counters through
stable rustc flags, runs the class parser, the jimage reader, the verifier and both compilers on mutated bytes.
`cgen` writes Java programs that `difftest.sh` runs on HotSpot and on cortado in seven modes (interpreter, template
JIT and optimizing JIT at the first call, the second and their own thresholds) and three stress modes.
`verifycmp.sh` compares cortado's verifier with HotSpot's on 2,000 mutants, and `jtreg.py` runs a slice of the
JDK's own tests. The bugs they found are fixed in code from chapters 3, 8, 9, 10, 12, 13, 14 and 15, each with a
regression program in `java/regress/`, `Pinned.java` (the Havlak hang) among them. The difftest's one wrong answer,
P50150's `NullPointerException` under `opt0stress`, was a collection that ran while a thread stood in Java code that
Rust called (`vm/src/safepoint.rs`, chapter 15's code): `NestedSafepoint.java` is that program made small, and
`p50150.sh` runs it many copies at a time, since it takes two threads at the right moment.

**VM:** e2-standard-2 VMs (jvm2, jvm3 and jvm4; the full difftest was split over jvm3 and jvm4).

## Run it

In `code/lab/` of tag `ch19` on your machine; from `cd` on, on the VM:

```
$ ./push.sh jvm2
$ ./on.sh jvm2
$ cd ~/code/ch19-testing && ./build.sh && ./run.sh
$ nohup ./fuzzall.sh 600 ~/f19 > /dev/null 2>&1 &
$ nohup ./difftest.sh 50000 500 ~/dt19 25 > ~/dt19.log 2>&1 &
$ ./prefix.sh ~/dt19
$ ./verifycmp.sh ~/seeds/cls 2000 ~/vc19
$ ./havlak.sh ~/hv19 10 240 -Xjit:opt -Xtrace:gc -Xmx24m
$ ./p50150.sh 56 8
```

`run.sh` runs every tool at a reader's budget (about 6 minutes on an e2-standard-2). `jtreg.py` needs a sparse checkout of the JDK's
tests at tag jdk-21+35 (see its header) and takes the mode from `CORTADO_FLAGS`. `havlak.sh` needs Are We Fast Yet
in `~/awfy`: run `../ch16-template-jit/awfy-setup.sh` first. The whole of `code/` is pushed because `seeds.sh`
compiles programs of chapters 3 and 10 to 14 as fuzzing seeds.

## What you should see

`run.sh`: `regression runs: 20 the same, 0 different`, `unique crashes: 0` for each of the four fuzz targets,
`same verdict, same message 179` of 200 mutants, and `run 20, same 20, different 0` in each of the seven modes.
`difftest.sh` over 500 programs: 500 the same in each of the seven modes; under stress some runs hit the 120 s
limit in the warm-up loop, and one (P50150 under `opt0stress`, on the cortado before the safepoint fix) printed a
`NullPointerException` HotSpot does not. `p50150.sh 56 8`: `56 as HotSpot, 0 different` (before the fix, 33
different, most of them panics). `verifycmp.sh`: 1,783 same message, 198 both accept, 18 same error with
another message, 1 different verdict. jtreg: 108 eligible tests, 65 pass, 42 fail on cortado only, 1 fails on
HotSpot too, in every mode. `havlak.sh`: every run finishes.

## Results to compare with, and time

`results/raw/ch19-build.txt`, `ch19-regress.txt`, `ch19-run.txt`, `ch19-fuzz-{classfile,jimage,verify,jit}.txt`,
`ch19-difftest.txt` (both halves, with `prefix.sh`), `ch19-difftest-p50025.txt`, `ch19-p50150.txt` and
`ch19-p50150-*.txt` (before and after the fix),
`ch19-verifycmp.txt`, `ch19-jtreg.txt` (all seven modes), `ch19-havlak.txt`, `ch19-pinned.txt`, `ch19-exit.txt`,
`ch19-p20622.txt`, `ch19-warm-jit.txt`, `ch19-verify-base.txt`; the branch's earlier runs in `testprep-*.txt`
and the evidence before each fix in `ch19-*-before.txt`. Each fuzz target takes 10 minutes, each half of the
difftest about 37 minutes, each jtreg mode 8 to 10 minutes, `havlak.sh` about 90 s a run, `p50150.sh 56 8`
about 35 s.

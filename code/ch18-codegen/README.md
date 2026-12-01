# Chapter 18: An optimizing JIT: code quality

Chapter 17's compiler gets registers, with linear-scan allocation, drops the null and range checks it can prove
useless, and replaces a few library methods with instructions (intrinsics). Register code makes the collector's
job harder, so the chapter adds oop maps, safepoint polls and card marks for it. Then cortado's three tiers meet
HotSpot's three on the full benchmark table, Are We Fast Yet included.

**VM:** an e2-standard-2 (jvm2). Hardware counters and the stress runs used a spot c4-standard-4 with a PMU.

## Run it

In `code/lab/` of tag `ch18` on your machine; from `cd` on, on the VM:

```
$ ./push.sh jvm2
$ ./on.sh jvm2
$ cd ~/code/ch18-codegen && ./build.sh && ./run.sh
$ ./bench.sh
$ ../ch16-template-jit/awfy-setup.sh && ./awfy.sh
$ ./threads.sh 5
$ ./warstories.sh
$ nohup ./longjobs.sh > out/longjobs.log 2>&1 &
```

The whole of `code/` is pushed: `compile.sh` compiles chapters 10 to 17's programs and `run.sh` uses chapter 16's
`asm-expect.py`. `build.sh` also runs clippy and `cargo fmt --check`. The counters and the stress runs used a spot
C4, as in chapter 16 (from `code/lab/`, measured from `cd` on, deleted from your machine when the job is done):

```
$ ./free-vm.sh jvm-c4 c4-standard-4 --performance-monitoring-unit=standard \
    --provisioning-model=SPOT --instance-termination-action=DELETE
$ ./setup-vm.sh jvm-c4
$ ./push.sh jvm-c4
$ ./on.sh jvm-c4
$ cd ~/code/ch18-codegen && ./build.sh && ../ch16-template-jit/awfy-setup.sh && ./counters.sh
$ nohup ./stressjobs.sh > out/stressjobs.log 2>&1 &
$ gcloud compute instances delete jvm-c4 --zone=us-central1-a --quiet
$ gcloud compute instances list --filter=name=jvm-c4
```

`counters.sh` sets `kernel.perf_event_paranoid` with sudo and ends with `perf record` of Fib and Loops.

## What you should see

`run.sh`: `140 cases`, `same: 2, different: 0`, `threads: 30 runs, 0 different`, and last
`JIT -Xjit:opt,threshold=0,sync : same 119, different 0`. `longjobs.sh` adds `nopasses`, `noregs` and `-Xjit:opt`,
119 the same each; `stressjobs.sh` gives `same 97, different 0` twice; `threads.sh 5` gives `150 runs, 0
different`. `bench.sh`: fib(30) whole run 166.7 ms optimized, 202.0 ms with templates, 53.2 ms on C2.
`awfy.sh`: Richards warm 1402.5 ms optimized, 90.9 ms on C2.

## Results to compare with, and time

`results/raw/ch18-build-std2.txt`, `ch18-run-std2.txt` (with `ch18-compare-std2.txt`, `ch18-ir-std2.txt`,
`ch18-tiers-std2.txt`, `ch18-disasm-std2.txt`), `ch18-bench-std2.txt`, `ch18-awfy-std2.txt`,
`ch18-threads-std2.txt`, `ch18-warstories-std2.txt`, `ch18-difftest-std2.txt`; from the C4 `ch18-c4-create.txt`,
`ch18-counters-c4.txt`, `ch18-stress-c4.txt`, `ch18-c4-delete.txt`.
`ch18-build-std2.txt` is an incremental build (16.0 s); a build from nothing is not recorded. The long jobs'
and `awfy.sh`'s times are not recorded.

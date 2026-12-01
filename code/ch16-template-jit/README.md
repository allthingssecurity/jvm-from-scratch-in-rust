# Chapter 16: A template JIT

After a couple of hundred calls, cortado turns a method's bytecode into x86-64 code, one fixed sequence per
instruction: a template JIT. It adds the `jit` crate (an assembler checked against GNU as), a code cache whose
pages are never writable and executable at once, bail-outs to the interpreter, calls between compiled and
interpreted code, a compiler thread, and safepoint polls and card marks in compiled code. New flags: `-Xint`, `-Xjit`.

**VM:** an e2-standard-2 (jvm2). Hardware counters need a spot c4-standard-4 with a PMU.

## Run it

`supercall.sh` runs chapter 15's cortado from `~/ch15`. In `code/lab/` of tag `ch16`; from `cd` on, on the VM:

```
$ ./push.sh jvm2
$ ./push-tag.sh jvm2 ch15
$ ./on.sh jvm2
$ cd ~/ch15/code/cortado && cargo build --release
$ cd ~/code/ch16-template-jit && ./build.sh && ./run.sh
$ ./awfy-setup.sh && ./bench.sh
$ nohup ./longjobs.sh > out/longjobs.log 2>&1 &
$ ./pools.sh
$ ./warstories.sh
```

`awfy-setup.sh` clones Are We Fast Yet from GitHub at commit 23a67e7 and compiles it into `~/awfy`. For the counters, a spot C4
from `code/lab/`, measured from `cd` on, then deleted from your machine once the stress job is done:

```
$ ./free-vm.sh jvm-c4 c4-standard-4 --performance-monitoring-unit=standard \
    --provisioning-model=SPOT --instance-termination-action=DELETE
$ ./setup-vm.sh jvm-c4
$ ./push.sh jvm-c4
$ ./on.sh jvm-c4
$ cd ~/code/ch16-template-jit && ./build.sh && ./awfy-setup.sh && ./counters.sh
$ EVENT=cycles ./profile.sh Fib 30 20
$ EVENT=cycles ./profile.sh Loops 20000
$ EVENT=cycles ./annotate.sh Fib 30 20
$ nohup ./stressjobs.sh > out/stressjobs.log 2>&1 &
$ gcloud compute instances delete jvm-c4 --zone=us-central1-a --quiet
$ gcloud compute instances list --filter=name=jvm-c4
```

`counters.sh` and `main`'s `profile.sh` set `kernel.perf_event_paranoid` with sudo (the tag's `profile.sh` lacks
that line). The jobs write `out/log/difftest.txt` and `out/log/stress.txt`.

## What you should see

`run.sh`: `135 cases`, 23 jit tests passed, `same: 7, different: 0`, and last
`JIT -Xjit:threshold=0,sync : same 104, different 0`. `longjobs.sh` adds `threshold=1,sync` and `-Xjit`, 104 the
same each; `stressjobs.sh` gives `same 88, different 0` twice. `bench.sh`: fib(30) 341.7 ms interpreted, 193.2 ms
compiled, 113.8 ms on `java -Xint`, 49.2 ms on C1. `pools.sh`: `50 of 50 the same as HotSpot`.

## Results to compare with, and time

`results/raw/ch16-build-std2.txt`, `ch16-run-std2.txt`, `ch16-bench-std2.txt`, `ch16-difftest-std2.txt`,
`ch16-pools-std2.txt`, `ch16-warstories-std2.txt`; from the C4 `ch16-c4-create.txt`, `ch16-counters-c4.txt`,
`ch16-profile-c4.txt`, `ch16-annotate-c4.txt`, `ch16-stress-c4.txt`, `ch16-c4-delete.txt`. A build
from nothing with tests takes about 110 s on a fresh e2-standard-2, `setup-vm.sh` about 3 minutes on the C4
(`results/verify/ch16-build-jvmv-std.txt`, `ch16-setup-jvmv-c4.txt`). The long jobs' times are not recorded.

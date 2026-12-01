# Chapter 15: Threads and monitors

Each `java.lang.Thread` becomes an OS thread running its own interpreter over one shared heap, with
`synchronized` (thin locks that inflate), `wait`, `notify`, `park`, the CAS and volatile accesses of
`java.util.concurrent`, safepoints for chapter 14's moving collector, the JDK's own threads, and the Java memory
model on x86-64. At the end the JDK's thread pools run and print what HotSpot prints.

**VM:** an e2-standard-2: two vCPUs, so two threads really run at once. The results are from jvm2.

## Run it

In `code/lab/` of tag `ch15` on your machine; from `cd` on, on the VM. `run.sh` includes `classes.sh`,
`signals.sh`, `fences.sh`, `jmm.sh`, `earlier.sh` and `stress.sh`; the last three lines are the rest.

```
$ ./push.sh jvm1
$ ./on.sh jvm1
$ cd ~/code/ch15-threads && ./build.sh && ./run.sh
$ ./locks.sh
$ ./profile.sh
$ ./sb.sh 100000
```

`speed.sh` compares with chapter 14's cortado in `~/ch14`. `push-tag.sh` is not in tag `ch15`: run the first line
from `main`'s `code/lab/`, the second on the VM, after `run.sh` (it compiles the programs `speed.sh` runs):

```
$ ./push-tag.sh jvm1 ch14
$ cd ~/code/ch15-threads && ./baseline.sh && ./speed.sh
```

`profile.sh` sets `kernel.perf_event_paranoid` with sudo. `main`'s `signals.sh` starts the JVMs through `env
--ignore-signal=HUP` or `env --default-signal=HUP`; the tag's copy, run under nohup, leaves SIGHUP ignored in
every case. The results were made with `main`'s copy.

## What you should see

`Counter` prints `with synchronized: 2000000`; this chapter's programs give `same: 8, different: 1` (HotSpot
lists a `Notification Thread` in `SystemThreads`), and the end of `run.sh`:

```
== earlier chapters' programs, compared
...
same: 5, different: 1
same: 8, different: 1
== and under -Xgc:stress,verify
under -Xgc:stress,verify, the same as HotSpot: 76, different: 0
threads under -Xgc:stress,verify, the same as HotSpot: 6, different: 0
```

The lines before read `same: 7`, `51`, `11` and `8`; the two differences are chapter 13's and chapter 14's
`Full`. `locks.sh`: an uncontended `synchronized` costs cortado 134 to 143 ns, HotSpot's interpreter 46 to 47 ns.
`sb.sh 100000`: with `-Xjmm:release`, volatile fields show the forbidden `(0, 0)` 32 times in 102,400,000 tests.

## Results to compare with, and time

`results/raw/ch15-build-std2.txt`, `ch15-run-std2.txt`, `ch15-locks-std2.txt` (with `profile.sh`'s output),
`ch15-jmm-std2.txt`, `ch15-speed-std2.txt`. A build from nothing takes about 100 s on a fresh e2-standard-2,
tests included (`results/verify/ch15-build-jvmv-std.txt`). `speed.sh` runs each program six times on two builds,
about 3 minutes, most of it Sieve's 10 to 11 s runs.

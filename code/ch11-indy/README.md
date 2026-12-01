# Chapter 11: invokedynamic and method handles

cortado runs `invokedynamic`: the first time a call site runs, the JDK's bootstrap method (Java code) decides its
target, and the VM finishes the method handle machinery with five intrinsics of its own. String concatenation,
lambdas, the hidden classes the JDK spins at run time and dynamically-computed constants (condy) all work, and
the JDK's own trace of the linkage reads the same on both JVMs.

**VM:** the free e2-micro. `time.sh` and `profile.sh` measure on jvm2, an e2-standard-2.

## Run it

On your machine, in `code/lab/` of tag `ch11`:

```
$ ./push.sh jvm-micro
$ ./on.sh jvm-micro
```

The whole of `code/`: `run.sh` ends by running chapter 10's programs again from `../ch10-boot`. On the VM:

```
$ cd ~/code/ch11-indy && ./build.sh && ./run.sh
```

On an e2-standard-2, after the same push and build (`profile.sh` uses sudo for `perf_event_paranoid`, as
chapter 4's did):

```
$ ./compile.sh
$ ./time.sh
$ ./profile.sh
```

## What you should see

```
same      Lambda: 11 lines of linkage trace
same      Concat: 53 lines of linkage trace
...
same: 8, different: 3
...
same: 7, different: 0
```

The three differences are `Streams`, `Records` and `Formatted`, which link their call sites and then stop: they
need reflection and the JDK's class loaders, chapter 12. The last line is chapter 10's programs, unchanged.
`classes.sh` counts Hello at 479 classes on HotSpot and 297 on cortado; Concat adds 87 and 108, with six hidden
LambdaForm classes on both. `time.sh` on jvm2: Concat in 112.6 ± 7.7 ms on cortado and 112.2 ± 7.3 ms on
`java -Xint -XX:+UseSerialGC -Xshare:off`.

## Results to compare with, and time

`results/raw/ch11-build-micro.txt`, `ch11-run-micro.txt` (`ch11-run-std2.txt`, `ch11-build-std2.txt` on jvm2),
`ch11-time-std2.txt`, `ch11-profile-std2.txt`.
`build.sh` rebuilt cortado after chapter 10's build in 191 s on the e2-micro, 73 unit tests included; from nothing
it took 351 s on a fresh e2-micro (`results/verify/ch11-build-jvmv-micro.txt`).

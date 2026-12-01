# Chapter 13: Garbage collection I: mark and sweep

cortado gets its first garbage collector: mark and sweep, with the world stopped, over a heap that can now be
walked object by object and reuses freed memory through free lists. The work is in finding every reference: the
interpreter's frames (from the verifier's types), chapter 12's JNI handles, and the VM's own tables. New flags:
`-Xms`, `-Xtrace:gc` (HotSpot's `-Xlog:gc` format) and `-Xgc:stress`, which collects at every GC point.

**VM:** an e2-standard-2 (chapter 2's machine table). The chapter's Try it output is from an e2-micro, and
`gcs.sh` measured on jvm1, an e2-standard-2.

## Run it

On your machine, in `code/lab/` of tag `ch13`:

```
$ ./free-vm.sh jvm1 e2-standard-2
$ ./setup-vm.sh jvm1
$ ./push.sh jvm1
$ ./on.sh jvm1
```

The whole of `code/`: `run.sh` compares the programs of chapters 4 to 12 again and runs them under
`-Xgc:stress`. On the VM:

```
$ cd ~/code/ch13-gc && ./build.sh && ./run.sh
```

`run.sh` includes `sizing.sh`, `gcs.sh` (16 MB and `SIZE=64m`), `stress.sh` and `profile.sh`, which sets
`kernel.perf_event_paranoid` with sudo. `main`'s `gcs.sh` adds `ms += 0` to its awk: the tag's copy compares
pause times as strings, so its "longest" can be wrong. The results were made with `main`'s copy.

## What you should see

```
== Churn, chapter 5's program: 10 million objects, -Xtrace:gc
0
[gc] GC(0) Pause Full (Allocation Failure) 7M->0M(8M) 11.153ms
...
same: 4, different: 2
...
under -Xgc:stress, the same as HotSpot: 73, different: 0
```

The two differences are `Weak` (cortado treats weak references as strong until chapter 14) and `Full` (1836
arrays of 8 KB fit in HotSpot's 16 MB, 1989 in cortado's). The earlier chapters' lines read `same: 7`, `51`, `11`
and `8`, all with `different: 0`. `gcs.sh` with 16 MB: Churn makes 53 collections in 10.9 to 11.7 ms on HotSpot's
Serial and 10 in 173 to 177 ms on cortado, longest 18.0 to 18.7 ms.

## Results to compare with, and time

`results/raw/ch13-build-micro.txt`, `ch13-run-micro.txt` (`ch13-run-std2.txt`, `ch13-build-std2.txt` on jvm2),
`ch13-gcs-std2.txt`, `ch13-sizing-std2.txt`.
`build.sh` builds from nothing and runs 81 unit tests in 522 s on the e2-micro, 98 s on a fresh e2-standard-2
(`results/verify/ch13-build-jvmv-std.txt`). Each `gcs.sh` pass runs three programs on two JVMs three times: about
20 s by the elapsed times in `ch13-gcs-std2.txt`.

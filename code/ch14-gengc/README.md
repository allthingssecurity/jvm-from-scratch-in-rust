# Chapter 14: Garbage collection II: generations

cortado's heap splits in two: new objects go to a young generation, and a young collection copies the few
survivors and forgets the rest. Copying moves objects, so every root must be found and rewritten; a card table
and a write barrier tell a young collection which old objects point into the young generation. At the end come
`java.lang.ref`'s weak, soft and phantom references. New flag: `-Xgc:verify`.

**VM:** an e2-standard-2 (chapter 2's machine table). The chapter's Try it output is from an e2-micro; `gcs.sh`
measured on jvm1 and `bench.sh` on jvm2, both e2-standard-2.

## Run it

On your machine, in `code/lab/` of tag `ch14` (the last line runs on the VM):

```
$ ./push.sh jvm1
$ ./on.sh jvm1
$ cd ~/code/ch14-gengc && ./build.sh && ./run.sh
```

`gcs.sh` and `bench.sh` also run chapter 13's cortado, from `~/ch13` on the VM. `push-tag.sh` is not in tag
`ch14`: run it from `main`'s `code/lab/` (first line), then, on the VM, build the copy with `baseline.sh`:

```
$ ./push-tag.sh jvm1 ch13
$ cd ~/code/ch14-gengc && ./compile.sh && ./baseline.sh && ./gcs.sh
$ ./bench.sh
$ ./profile.sh
```

`bench.sh` copies cortado to `~/nobarrier`, takes the card mark out and builds it. `profile.sh` sets
`kernel.perf_event_paranoid` with sudo. As in chapter 13, `main`'s `gcs.sh` adds `ms += 0` so pauses compare as
numbers; the results were made with it.

## What you should see

```
[gc] heap: eden 4416K, survivors 2 x 512K, old 10944K of 10944K
...
same: 7, different: 2
...
under -Xgc:stress,verify, the same as HotSpot: 76, different: 0
```

This chapter's two differences are `Full` (how each JVM divides 16 MB) and `Clean` (section 14.7). The earlier
chapters' lines read `same: 7`, `51`, `11` and `8` with no difference, then `same: 5, different: 1`, chapter 13's
`Full`. `gcs.sh` with 16 MB: Churn 35 young collections, 33.4 to 34.9 ms in all on cortado, against 10
full ones, 172 to 174 ms, on chapter 13's. `bench.sh`: 50 million reference stores in 5.119 s on chapter 13's
cortado, 5.822 s on this one, 6.239 s without the card mark.

## Results to compare with, and time

`results/raw/ch14-build-micro.txt`, `ch14-run-micro.txt` (`ch14-run-std2.txt`, `ch14-build-std2.txt` on jvm2),
`ch14-gcs-std2.txt`, `ch14-bench-std2.txt`.
`build.sh` runs 85 unit tests in 558 s on the e2-micro (`ch14-build-micro.txt`); about 100 s on a fresh
e2-standard-2 (`results/verify/ch14-build-jvmv-std.txt`). `gcs.sh` takes about 80 s and `bench.sh` about 2 minutes
by the times in their results files.

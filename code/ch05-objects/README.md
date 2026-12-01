# Chapter 5: Objects, arrays and a heap

cortado gets a heap: one block of memory and a pointer that only moves forward, with no garbage collector (that is
chapter 13). The chapter decides the object layout (an 8-byte header, then the fields), adds the instructions
that create objects and arrays and read and write them, static fields and class initializers, and puts cortado's
layout next to HotSpot's as JOL reports it. The heap is cortado's first `unsafe` code.

**VM:** the free e2-micro. `bench.sh` and `profile.sh` measure on jvm2, an e2-standard-2.

## Run it

On your machine, in `code/lab/` of tag `ch05`:

```
$ ./push.sh jvm-micro cortado ch05-objects
$ ./on.sh jvm-micro
```

On the VM:

```
$ cd ~/code/ch05-objects && ./build.sh && ./run.sh
$ ./layout.sh
```

`layout.sh` downloads JOL 0.17 from Maven Central into `~/jol` the first time and checks its SHA-256. On an
e2-standard-2, after the same push and build:

```
$ ./compile.sh
$ ./bench.sh
$ ./profile.sh
```

## What you should see

```
== every test program on both
same      Point: 5 lines, exit status 0
...
same      Trees: 1 lines, exit status 0
same: 6, different: 0
```

Bounds, NullField and StoreCheck stop where HotSpot throws, with HotSpot's message (NullField's only its first
half) and `cortado: stopped: exceptions arrive in chapter 7`. Churn fills the heap:
`[heap] 67108856 of 67108864 bytes used, 4194303 objects and arrays`, and 1048575 objects with `-Xmx16m`, where
HotSpot finishes after 53 collections. `layout.sh` shows cortado's `Point` at 32 bytes next to JOL's.
`bench.sh` on jvm2: Sieve 10.951 s on cortado, 2.316 s on `java -Xint`; Trees 953.3 ms against 448.2 ms.

## Results to compare with, and time

`results/raw/ch05-build-micro.txt`, `ch05-run-micro.txt` (`ch05-run-std2.txt` on jvm2), `ch05-layout-micro.txt`,
`ch05-layout-std2.txt`, `ch05-bench-std2.txt`, `ch05-profile-std2.txt`.
`build.sh` after chapter 4's build took 12.8 s on the e2-micro (`ch05-build-micro.txt`); a build from nothing took
81.9 s on a fresh e2-micro (`results/verify/ch05-build-jvmv-micro.txt`). `bench.sh` takes about three minutes on
the e2-standard-2, nearly all of it Sieve.

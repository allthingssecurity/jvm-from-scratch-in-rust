# Chapter 7: Exceptions

cortado throws: `athrow`, the exception tables javac writes for `try`, `finally` and try-with-resources, the search
for a handler through a thread's frames, and stack traces with line numbers. Every error the VM has detected since
chapter 4 becomes a real exception a program can catch, with HotSpot's message, including the second half of the
helpful NullPointerException text. java.lang's exception classes are stand-ins in `java/lang-standin/` until
chapter 10 loads the JDK's.

**VM:** the free e2-micro. `bench.sh` and `profile.sh` measure on jvm2, an e2-standard-2.

## Run it

On your machine, in `code/lab/` of tag `ch07`:

```
$ ./push.sh jvm-micro cortado ch06-invoke ch07-exceptions
$ ./on.sh jvm-micro
```

`compile.sh` also compiles chapter 6's programs from `../ch06-invoke`. On the VM:

```
$ cd ~/code/ch07-exceptions && ./build.sh && ./run.sh
```

On an e2-standard-2, after the same push and build:

```
$ ./compile.sh
$ ./bench.sh
$ ./profile.sh
```

## What you should see

```
== every test program on both
same      Catch: 11 lines, exit status 0
...
DIFFERENT Overflow: exit status 1 (HotSpot) and 1 (cortado)
...
same: 12, different: 1
== chapter 6's errors and the null call, thrown now
...
same: 11, different: 2
```

The three differences are explained in the chapter: `Overflow`'s first frame names line 4 on HotSpot and line 5 on
cortado (both print 1,024 frames), `CallSide` is chapter 6's conflict, and for `CallSideV` HotSpot shows one more
frame, `at Both.side(Both.java)`. "Without HotSpot's loader text" marks messages compared without HotSpot's
class loader parenthesis. `bench.sh` on jvm2: a new exception thrown and caught costs 657 ns on cortado and
1379 ns on `java -Xint`.

## Results to compare with, and time

`results/raw/ch07-build-micro.txt`, `ch07-run-micro.txt` (`ch07-run-std2.txt`, `ch07-build-std2.txt` on jvm2),
`ch07-bench-std2.txt`, `ch07-profile-std2.txt`.
`build.sh` after chapter 6's build took 33 s on the e2-micro (57 unit tests); from nothing it took 162 s on a fresh
e2-micro (`results/verify/ch07-build-jvmv-micro.txt`). `bench.sh` takes under a minute on the e2-standard-2.

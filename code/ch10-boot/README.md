# Chapter 10: Booting java.base

cortado starts the JDK the way HotSpot does, in HotSpot's order: it makes Strings and `Class` objects, writes in
Rust the natives the boot reaches, gives the library its `Unsafe`, runs `System.initPhase1`, and prints `Hello`
through the JDK's own `System.out`. The stand-ins of chapters 4 to 8 go away; the JDK's `Throwable` prints the
stack traces, and the same class files now run on both JVMs.

**VM:** the free e2-micro. `time.sh` and `natives-count.sh` measure on jvm2, an e2-standard-2.

## Run it

On your machine, in `code/lab/` of tag `ch10`:

```
$ ./push.sh jvm-micro
$ ./on.sh jvm-micro
```

The whole of `code/`: `compile.sh` compiles the programs of chapters 4 to 9 so that `run.sh` can compare them.
On the VM:

```
$ cd ~/code/ch10-boot && ./build.sh && ./run.sh
```

On an e2-standard-2, after the same push and build:

```
$ ./compile.sh
$ ./time.sh
$ ./natives-count.sh
```

## What you should see

```
== Hello on cortado
Hello
[heap] 72288 of 67108864 bytes used, 1194 objects and arrays
...
same: 7, different: 0
...
same: 51, different: 4
```

The four differences among chapters 4 to 9's 55 programs are `CallSide`, `CallSideV`, `Overflow` and `Circle`,
which the chapter explains. Along the way: HotSpot's boot registers 139 natives and links 61 by name, cortado
calls 55, all of them natives HotSpot binds too; by the end of `initPhase1` both have loaded the same 281 classes
(HotSpot four more, for threads cortado does not start yet). That HotSpot count moves between runs (284 classes
and 34 natives linked by name instead of 285 and 35, `results/verify/ch10-race-jvmv-micro.txt`); cortado's do not.
`time.sh` on jvm2: Hello in 59.8 ± 0.8 ms on cortado, 79.1 ± 0.9 ms on `java -Xint -XX:+UseSerialGC -Xshare:off`.
`natives-count.sh` counts 703 native methods declared in java.base.

## Results to compare with, and time

`results/raw/ch10-build-micro.txt`, `ch10-run-micro.txt` (`ch10-run-std2.txt`, `ch10-build-std2.txt` on jvm2),
`ch10-time-std2.txt`, `ch10-natives-count-std2.txt`.
`build.sh` builds cortado from nothing and runs its 72 unit tests in 419 s on the e2-micro.

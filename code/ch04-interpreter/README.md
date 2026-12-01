# Chapter 4: An interpreter

cortado starts running code. The new `vm` crate has frames, local variables, an operand stack and a loop that
executes one instruction at a time; the new `cortado` binary takes the place of `java`. The scope is static methods
of our own classes and numbers only, no objects and no JDK: enough for fib(30) and for Java's arithmetic rules,
checked against HotSpot's interpreter on the same programs. A stand-in `Out` class prints through Rust natives.

**VM:** the free e2-micro. `bench.sh` and `profile.sh` measure on jvm2, an e2-standard-2.

## Run it

On your machine, in `code/lab/` of tag `ch04`:

```
$ ./push.sh jvm-micro cortado ch04-interpreter
$ ./on.sh jvm-micro
```

On the VM (`run.sh` calls `compile.sh` itself):

```
$ cd ~/code/ch04-interpreter && ./build.sh && ./run.sh
```

On an e2-standard-2, after the same push and build:

```
$ ./compile.sh
$ ./bench.sh
$ ./profile.sh
```

`profile.sh` builds cortado's `profiling` profile and sets `kernel.perf_event_paranoid` to 1 with sudo for perf.

## What you should see

```
== fib(30), HotSpot -Xint and cortado
832040
832040
...
== every test program on both
same      Fib: 1 lines, exit status 0
...
same      Mandel: 2 lines, exit status 0
same: 7, different: 0
```

Then the classes loaded for Fib (HotSpot 445, cortado two), `-Xtrace:call`, division by zero on both, and the
recursion with no end: HotSpot's `-Xint` stops at 9838 frames, cortado after 1048574 frames at about 51 MB of
memory. `bench.sh` on jvm2: fib(30) 216.3 ± 8.9 ms on cortado, 117.6 ± 1.3 ms on `java -Xint`; Collatz 10.430 s
against 3.746 s; cortado starts in 1.3 ms against HotSpot's 43.5 ms.

## Results to compare with, and time

`results/raw/ch04-build-micro.txt`, `ch04-run-micro.txt` (`ch04-run-std2.txt` on jvm2), `ch04-bench-std2.txt`,
`ch04-profile-std2.txt`.
`build.sh` took 46.7 s on the e2-micro, 41 unit tests included. `bench.sh` runs each program 12 times on three
JVMs: about three and a half minutes on the e2-standard-2, most of it Collatz.

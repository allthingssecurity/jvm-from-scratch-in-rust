# Chapter 12: Reflection, modules and JNI

cortado's boot does the two steps HotSpot's does after `initPhase1`: `initPhase2` builds the module graph and
`initPhase3` makes the system class loader, which now loads `Hello` the way the `java` launcher does. The JDK gets
the reflection natives `Method.invoke` is built on, and cortado opens the door to C with JNI: loading a library,
binding natives by name, the `JNIEnv`, calls from C back into Java. The workspace takes its first outside crate,
`libc`, for `dlopen`.

**VM:** the free e2-micro. `time.sh` and the JNI timings measure on jvm2, an e2-standard-2.

## Run it

Push all of `code/`: `run.sh` ends by running chapter 11's and chapter 10's programs again. The first build
fetches the `libc` crate from crates.io, and `compile.sh` builds the C libraries in `c/` with gcc. In `code/lab/`
of tag `ch12` on your machine; the last line on the VM:

```
$ ./push.sh jvm-micro
$ ./on.sh jvm-micro
$ cd ~/code/ch12-jni && ./build.sh && ./run.sh
```

On an e2-standard-2, after the same push and build:

```
$ ./compile.sh
$ ./time.sh
```

## What you should see

```
== Hello on cortado: -Xtrace:startuptime
...
[startuptime] Initialize module system, 0.0450057 secs
[startuptime] Initialize the system class loader, 0.0006189 secs
Hello
== the modules of the boot layer
modules defined: HotSpot 62, cortado 62
the same modules and locations
...
same: 8, different: 0
...
same: 11, different: 0
...
same: 7, different: 0
```

The three `same` lines are this chapter's programs, chapter 11's and chapter 10's. `Bridge`'s natives bind by
name on both JVMs; `zip.sh` shows cortado with `-Xjni:jdk` opening the JDK's `libzip.so` and printing
`crc32 c5b37b7b`, as HotSpot does. On jvm2, an empty native call costs cortado 358 to 372 ns and
`java -Xint` 81 to 85 ns; `time.sh` gives Hello 114.2 ± 2.3 ms on cortado, 80.8 ± 2.1 ms on HotSpot without CDS.

## Results to compare with, and time

`results/raw/ch12-build-micro.txt`, `ch12-run-micro.txt` (`ch12-run-std2.txt`, `ch12-build-std2.txt` on jvm2),
`ch12-time-std2.txt`.
A clean build and the 77 unit tests took 635 s on the e2-micro.

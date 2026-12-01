# Chapter 1: Why write a JVM

Before writing a JVM, the chapter measures what HotSpot does in the 50 ms it takes to print "Hello": the phases of
its startup, the classes it loads, the natives it binds, the threads it starts, the methods it compiles. No
cortado yet. The programs are the six files in `java/` (Empty, Hello, Sleep, Concat, Lambda, Hot); there is one
script per measurement, and `run.sh` runs them all.

**VM:** none. You need a JDK 21 on your own machine (`java -version` says 21; on Ubuntu `sudo apt install
openjdk-21-jdk-headless`, on macOS `brew install openjdk@21`). The book's numbers come from jvm1, an e2-standard-2.

## Run it on your machine

Put the six programs of `java/` in an empty folder, then:

```
$ javac *.java
$ time java -XX:+UseSerialGC Hello
$ time java -XX:+UseSerialGC -Xshare:off Hello
$ java -XX:+UseSerialGC -Xshare:off -Xlog:startuptime Hello
$ java -XX:+UseSerialGC -Xshare:off -Xlog:class+load:file=load-off.txt Hello
$ wc -l load-off.txt
$ java -XX:+UseSerialGC -Xshare:off -Xlog:jni+resolve=debug:file=jni.txt Hello
$ grep -c "Registering JNI" jni.txt
$ grep -c Dynamic-linking jni.txt
$ java -XX:+UseSerialGC Sleep &
$ jcmd Sleep Thread.print | grep '^"'
$ javap -c Concat Lambda | grep invokedynamic
$ java -XX:+UseSerialGC -XX:+PrintCompilation Hot 20000
$ time java -XX:+UseSerialGC -Xint Hot 20000
$ time java -XX:+UseSerialGC Hot 20000
```

## Run it on a lab VM

With chapter 2's lab, from `code/lab/` on `main` (tags before `ch04` lack this folder); the last two on the VM:

```
$ ./push.sh jvm1 ch01-why
$ ./on.sh jvm1
$ sh ~/code/ch01-why/run.sh
$ bash ~/code/ch01-why/try.sh
```

`run.sh` adds hyperfine, strace, gdb and `perf stat` (`beforemain.sh` sets `kernel.perf_event_paranoid` to 1 with
sudo). `try.sh` types the commands above in a fresh folder, or one part: `time`, `cds`, `jit` and so on.

## What you should see

On jvm1: Hello takes 48.7 ± 1.8 ms, 98.8 ± 2.8 ms with `-Xshare:off` (hyperfine, 20 runs); a single `time` gives
`real 0m0.050s` and `0m0.102s`. `wc -l load-off.txt` gives 479 (444 with the CDS archive). 139 natives are
registered in bulk and 61 linked by name. `Hot 20000` takes 0.337 s with `-Xint` and 0.079 s without. On your own
machine, class counts differ by a few and times by a lot.

## Results to compare with, and time

`results/raw/ch01-try-*.txt` (the commands above), `ch01-time.txt`, `ch01-phases.txt`, `ch01-cds.txt`,
`ch01-classes.txt`, `ch01-natives.txt`, `ch01-beforemain.txt`, `ch01-jit.txt`, and `ch01-run.txt` for all of
`run.sh`; `results/verify/ch01-run-jvmv-micro.txt` is the same on an e2-micro.
`run.sh` takes about a minute on an e2-standard-2 (its own comment). The commands above each finish in under a
second on jvm1, except `Sleep`, which sleeps for three.

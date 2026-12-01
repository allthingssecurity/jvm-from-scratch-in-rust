# Chapter 8: Loading and linking

cortado reads the JDK's `lib/modules` with its own reader (the new `jimage` crate and `cjimage` binary), loads
java.base from it with a boot class loader, and follows JVMS chapter 5: two class loaders and their namespaces,
linking, lazy resolution, and initialization in all twelve steps, including an initializer that throws. `cjavap`
learns `--module java.base`. Its stand-ins for java.lang's exceptions now come in through `--patch-module`.

**VM:** the free e2-micro. `load.sh` and `diff.sh` measure on jvm2, an e2-standard-2.

## Run it

Push all of `code/`: `compile.sh` compiles programs from chapters 4 to 7, and `diff.sh` uses chapter 3's
`compare.py`. `vmclasses.sh`, which `run.sh` calls, downloads one HotSpot source file from GitHub. In `code/lab/` of
tag `ch08` on your machine; the last line on the VM:

```
$ ./push.sh jvm-micro
$ ./on.sh jvm-micro
$ cd ~/code/ch08-loading && ./build.sh && ./run.sh
```

On an e2-standard-2, after the same push and build (`diff.sh` reads the class list `load.sh` writes):

```
$ ./load.sh > /dev/null; ./diff.sh
$ ./load.sh
```

## What you should see

`cjimage info` and `cjimage list` are byte for byte the JDK's `jimage` (`same as jimage info`, 28666 lines,
`same as jimage list`, `java.base classes: 7634`), `cjimage get` gives `java/lang/Object.class` with the same
SHA-256 as `jimage extract`, then:

```
DIFFERENT Overflow: exit status 1 (HotSpot) and 1 (cortado)
...
same: 12, different: 1
...
same: 14, different: 0
...
same: 3, different: 0
```

then the order classes are loaded and initialized on both JVMs, and `cortado loaded 156 classes` from HotSpot's
own list. `diff.sh`: `identical: 7633`, `different: 0`. `load.sh` on jvm2: cortado loads all 7,633 classes in
600 to 1,176 ms and links them in 29 to 40 ms; HotSpot loads them in 391 to 411 ms; whole processes 770.4 ± 9.0 ms
and 564.7 ± 5.9 ms.

## Results to compare with, and time

`results/raw/ch08-build-micro.txt`, `ch08-run-micro.txt` (`ch08-run-std2.txt`, `ch08-build-std2.txt` on jvm2),
`ch08-diff-std2.txt`, `ch08-load-std2.txt`. `ch08-jimage-time-std2.txt` (`cjimage list` 99.3 ms, `jimage list`
948.0 ms) and `ch08-circle-ch07-std2.txt` (chapter 7's cortado on the class circle) are quoted in the chapter,
but no script in this folder makes them.
`build.sh` took 133 s on the e2-micro. `diff.sh` takes about 85 s on the e2-standard-2 (javap 78.1 s, cjavap
4.8 s).

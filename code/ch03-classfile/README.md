# Chapter 3: Class files

The `classfile` crate grows from eight bytes to the whole class file: the constant pool, modified UTF-8, fields,
methods, every attribute, stack maps and annotations, with an error and a byte offset for any input it does not
like, and no panics. `cjavap` becomes cortado's own javap, and its output must be identical, line for line, to
`javap -v -p` on every class of java.base.

**VM:** the free e2-micro (`run.sh` diffs `java.lang`, 774 classes). The diff over all of java.base and the
timings ran on jvm2, an e2-standard-2.

## Run it

On your machine, in `code/lab/` of tag `ch03`:

```
$ ./push.sh jvm-micro cortado ch02-lab ch03-classfile
$ ./on.sh jvm-micro
```

`run.sh` compiles `../ch02-lab/Hello.java`, hence `ch02-lab`. On the VM:

```
$ cd ~/code/ch03-classfile && ./build.sh && ./run.sh
$ python3 -I layout.py out/Hello.class
```

On an e2-standard-2 (`jvm1`), after the same push and build:

```
$ ./diff.sh
$ ./features.sh
$ ./time.sh
```

`layout.py` on `main` prints an `offset   size  part` header line that the tag's copy lacks; the rest is the same.

## What you should see

`build.sh` passes 20 tests. `run.sh` prints cjavap's Hello (`major version: 65`), then `identical: 11` for the
zoo of test classes, the three broken files (`at byte 98: truncated: need 21 bytes, 2 left`, `at byte 10: constant
pool index 99 is not a Class`, `at byte 125: malformed modified UTF-8`) next to javap's and java's messages, and
for `java.lang`:

```
javap printed 774 classes, cjavap 774
identical: 774
different: 0
```

`diff.sh` over all of java.base: `classes: 7633`, javap 82.91 s, cjavap 4.92 s, 4,708,646 lines each, `identical:
7633`, `different: 0`.

## Results to compare with, and time

`results/raw/ch03-build-micro.txt`, `ch03-run-micro.txt` (`ch03-run-std2.txt` on jvm2), `ch03-layout-micro.txt`,
`ch03-boot-micro.txt`, `ch03-diff-javabase-std2.txt`, `ch03-features-std2.txt`, `ch03-time-std2.txt`.
`build.sh` took 52.5 s on the e2-micro. In `run.sh`, the `java.lang` diff took 10.5 s for javap and 0.73 s for
cjavap. `diff.sh` takes about 90 s on the e2-standard-2 and `time.sh` about 4 minutes (three runs of 75 s javap
and 5 s cjavap).

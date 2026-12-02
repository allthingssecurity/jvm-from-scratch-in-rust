# Chapter 20: Spring Boot on cortado

cortado runs a Spring Boot 3.5 web application with embedded Tomcat: 30 jars, about seven thousand classes, one
REST endpoint. The chapter adds jar files and inflate in Rust (crate `zip`), the socket, epoll and file-system
natives (`os.rs`), class loaders of the program's own (`Loader::Program`), `-jar`, and two cuts to class metadata,
then measures start, memory and requests per second against HotSpot's interpreter, C1 and its default tiers.
New flags: `-jar`, `-Xtrace:metadata`.

**VM:** an e2-standard-2 (the book's numbers are from jvm1). The app's first build downloads about 55 MB from
Maven Central.

## Run it

In `code/lab/` of tag `ch20` on your machine; from `cd` on, on the VM:

```
$ ./push.sh jvm1
$ ./on.sh jvm1
$ cd ~/code/ch20-spring && ./setup.sh && ./build.sh
$ ./build-cortado.sh && ./compile.sh && ./run.sh
$ ./check-trace.sh -Xmx256m
$ ./rss.sh cortado -Xmx256m && ./classes.sh cortado -Xmx256m
$ ./metadata.sh && ./trim.sh
$ ./earlier.sh
$ OPT_FLAGS=-Xjit:opt ./measure.sh 5
$ FAT=1 WARM=none OPT_FLAGS=-Xjit:opt ./measure.sh 3
$ ./handshake.sh
```

The whole of `code/` is pushed because `earlier.sh` reruns the programs of chapters 15, 18 and 19. `setup.sh`
installs Maven, wrk and ab; `build-cortado.sh` builds cortado and runs its unit tests. `measure.sh` takes about 30
minutes, the fat-jar run about 7: run them under `nohup` with a log. `python3 table.py FILE` turns a `measure.sh`
output into medians and ranges. `trim.sh` attaches gdb to the running cortado. `handshake.sh` builds a second copy
of cortado in `~/variants/nofix` without chapter 20's `stop_the_world` fix; `nopd.sh` builds one in
`~/variants/nopd` with the old `getProtectionDomain0` stub.

## What you should see

`run.sh`: the app answers `Hello from Spring Boot` on HotSpot's interpreter and on cortado (first answer after
8172 ms, 15412 ms and 9157 ms with `-Xjit`), the fat jar answers on cortado, and last `same: 13, different: 0`.
`earlier.sh`: `same: 8, different: 1` (HotSpot's Notification Thread), 119 the same in each of chapter 18's five
difftest modes, `regression runs: 15 the same, 0 different`, and `same: 13, different: 0` three times.
`measure.sh` medians: first answer 7965 ms on HotSpot `-Xint`, 3957 ms on C1, 15170 ms on cortado `-Xint`, 9436 ms
with `-Xjit`, 8176 ms with `-Xjit:opt`; requests per second 843, 6775, 346, 576 and 902.

## Results to compare with, and time

`results/raw/ch20-build-std2.txt`, `ch20-prep-std2.txt`, `ch20-run-std2.txt`, `ch20-trace-std2.txt`,
`ch20-measure-exploded-std2.txt`, `ch20-measure-fat-std2.txt`, `ch20-rss-std2.txt`, `ch20-classes-std2.txt`,
`ch20-metadata-std2.txt`, `ch20-trim-std2.txt`, `ch20-gap-std2.txt`, `ch20-earlier-std2.txt`, `ch20-exit-std2.txt`,
`ch20-optcount-std2.txt` and `ch20-handshake-std2.txt`, all from one run on jvm1 (2026-12-01, 16:05 to 17:06 UTC).
Before the fixes, or from the first runs on jvm3: `ch20-rss-before-std2.txt`, `ch20-metadata-before-std2.txt`,
`ch20-walk-before-std2.txt`, `ch20-loaders-std2.txt`, `ch20-pd-std2.txt`, `ch20-nopd-std2.txt`,
`ch20-stopping-std2.txt`, `ch20-setup.txt`, `ch20-delete.txt`, and the `springprep-*` and `springcheck-*` files.
Three files came from short scripts run from `~/h20` on the VM and not kept in `code/`: `ch20-build-std2.txt`
(`cargo fmt --check`, clippy with `--all-targets`, `cargo test --release`), `ch20-exit-std2.txt` (chapter 19's
one-line `Exit0`, its source on the file's third line, on HotSpot and in cortado's three modes) and
`ch20-optcount-std2.txt` (`check-run.sh cortado -Xjit:opt -Xtrace:jit -Xmx256m` with no wrk, then the `[jit]`
lines counted by tier and the optimized methods by package).

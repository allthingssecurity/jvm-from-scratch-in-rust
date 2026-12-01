# Chapter 2: The lab

The chapter builds the lab (`code/lab/`: create a VM, install Rust 1.97, OpenJDK 21 and the tools, build hsdis),
tours HotSpot's tools (`tools.sh`), and creates the cortado workspace with two crates: `classfile`, which reads the
first eight bytes of a class file, and `cjavap`, which prints them. At the end cortado reads the `magic` field and
the version of Hello.class compiled for Java 21, 17 and 8.

**VM:** the free e2-micro (`jvm-micro`). `tools.sh` was also run on an e2-standard-2 (jvm2).

## Run it

On your machine, in `code/lab/` of tag `ch02` (see `../README.md`); from `cd` on, on the VM:

```
$ ./free-vm.sh jvm-micro
$ ./setup-vm.sh jvm-micro
$ ./push.sh jvm-micro cortado ch02-lab
$ ./on.sh jvm-micro
$ cd ~/code/ch02-lab && ./build.sh
$ ./run.sh
$ ./tools.sh
```

`tools.sh` sets `kernel.perf_event_paranoid` to 1 with sudo for `perf stat`; it goes back to 4 at the next boot.
Delete billed VMs with `./down.sh NAME` in `code/lab/`; the e2-micro can stay.

## What you should see

`setup-vm.sh` ends with `rustc 1.97.1`, `cargo 1.97.1`, `openjdk version "21.0.13.1"` and the installed
`hsdis-amd64.so`. `build.sh` builds two crates and passes 3 tests. `run.sh`:

```
== where the three files differ (byte number, then octal values)
  8  64 101
  8  75 101
...
== cjavap
Classfile out/21/Hello.class
  magic: 0xcafebabe
  minor version: 0
  major version: 65 (Java SE 21)
...
== not class files
cjavap: out/short.class: truncated: 6 bytes, a header needs 8
cjavap: /bin/ls: bad magic 0x7f454c46, expected 0xcafebabe
cjavap: out/missing.class: No such file or directory (os error 2)
exit status 1
```

`tools.sh` prints `classes loaded: 479` for Hello with `-Xshare:off`, `Hot::sum` compiled at tiers 3 and 4, C2's
code for it in Intel syntax, and 27913 class files in `lib/modules`.

## Results to compare with, and time

`results/raw/ch02-setup-micro.txt`, `ch02-build-micro.txt`, `ch02-run-micro.txt` (`ch02-run-std2.txt` on jvm2),
`ch02-tools-micro.txt` and `ch02-tools-std2.txt`.
Creating the e2-micro took 19.5 s and `setup-vm.sh` 400.5 s; a second fresh e2-micro took 583.9 s, so plan on 7
to 10 minutes (an e2-standard-2: 100 to 120 s). `build.sh` took 11.8 s on the e2-micro, tests included.

# The code of "A JVM from Scratch in Rust"

cortado is a Java virtual machine written from scratch in Rust, grown one layer per chapter: a class file parser,
an interpreter, a heap, class loading and the verifier, the boot of OpenJDK 21's own `java.base`, invokedynamic,
JNI, two garbage collectors, threads, and two JIT compilers that write x86-64 machine code. It depends on Rust's
standard library and the `libc` crate, nothing else. Every chapter ends with something that runs, next to HotSpot
(OpenJDK's JVM) on the same class files, so each result can be checked against the reference.

| Folder | What it holds |
|---|---|
| `cortado/` | The Cargo workspace. On `main` it is the latest chapter's; each tag holds one chapter's. |
| `chNN-*/` | One folder per chapter: `build.sh`, `run.sh`, the other scripts the chapter uses, its Java programs. |
| `ch00-probe/` | The lab probe that decided how the lab works (`results/raw/probe-REPORT.md`). |
| `lab/` | The scripts that create, set up and drive the lab VMs. |
| `tools/` | `check-listings.py`, which checks the book's listings against this code. Not needed to run anything. |

## The lab

Nothing in this book builds or runs on your laptop. Your machine runs `gcloud`, git and the scripts in `lab/`;
cortado and HotSpot run on Google Cloud VMs: x86-64, Ubuntu 24.04, zone us-central1-a, with Ubuntu's Rust 1.97
and OpenJDK 21.0.13. x86-64 because chapters 16 to 18 emit x86-64 code. You need a project with billing attached
(Compute Engine asks for it even for the free e2-micro).

```
$ git clone https://github.com/allthingssecurity/jvm-from-scratch-in-rust
$ cd jvm-from-scratch-in-rust
$ gcloud auth login
$ gcloud config set project YOUR-PROJECT-ID
$ gcloud services enable compute.googleapis.com
$ cd code/lab
$ ./free-vm.sh jvm-micro
$ ./setup-vm.sh jvm-micro
```

Setup takes 7 to 10 minutes on an e2-micro (`results/raw/ch02-setup-micro.txt`), about 2 on an e2-standard-2.
The scripts, one line each:

- `env.sh`: the shared settings (project, zone, image); override any of them from the environment, never edit it.
- `free-vm.sh NAME [MACHINE [GCLOUD-FLAGS...]]`: create a VM; the default is the free e2-micro with a 30 GB
  standard disk. `./free-vm.sh jvm1 e2-standard-2` makes a measuring VM.
- `setup-vm.sh NAME`: swap, Rust 1.97, OpenJDK 21, perf, gdb, strace, hyperfine, and an hsdis built from the JDK's
  source.
- `push.sh NAME [chNN-dir ...]`: copy `lab/` and the named folders of `code/` (all of `code/` if none are named) to
  `~/code` on the VM, without build outputs.
- `push-tag.sh NAME TAG`: copy `cortado/` as git tag TAG left it to `~/TAG/code` on the VM, for the chapters that
  compare with an earlier snapshot (14, 15, 16).
- `on.sh NAME ['command']`: log in, or run one command.
- `locked.sh NAME 'command'`: run a command while holding a lock on the VM, so a build never runs during a
  measurement. No single quotes inside the command.
- `record.sh NAME OUTFILE 'command'`: run a command and save its output after a header line (VM, machine type,
  kernel, date), with your project id and login name replaced. Most files in `results/raw/` were made this way.
- `resize.sh NAME MACHINE`: change a VM's machine type (it reboots).
- `down.sh NAME...`: delete VMs and their disks.
- `copy-to.sh`, `wait.sh`, `inside-vm-setup.sh`, `inside-hsdis-setup.sh`: used by `setup-vm.sh`.

The e2-micro is free within Google's free tier. An e2-standard-2 costs about $0.067 an hour while it exists,
running or not, and the C4 of chapters 16 and 18 is created as a spot VM: delete billed VMs with `down.sh` when
you are done. Timings are measured on an e2-standard-2, never on the e2-micro, whose CPU comes in bursts.

## Snapshots

Each chapter's cortado is a git tag, `ch02` to `ch21`; `main` is the latest chapter. Chapter 1 has no tag: it
builds nothing. To work on chapter 5, check out its tag in a second working tree, push it, and run it:

```
$ git worktree add ../ch05 ch05
$ cd ../ch05/code/lab
$ ./push.sh jvm-micro cortado ch05-objects
$ ./on.sh jvm-micro
$ cd ~/code/ch05-objects && ./build.sh && ./run.sh
```

The last line runs on the VM. `git checkout ch05` in place works too (`git checkout main` to come back). Each
`chNN-*/README.md` gives that chapter's folders to push and its extra steps.

- From chapter 8 on, a chapter's scripts compile programs from earlier chapters' folders, so their READMEs push
  all of `code/` (`./push.sh NAME`, no folder names).
- `push.sh` never deletes anything on the VM; `~/code` keeps the files of snapshots pushed before. cortado's own
  `Cargo.toml` and module declarations decide what cargo builds.
- Each tag `chNN` is the chapter's code plus one commit on top, "snapshot fixes from verification": the current
  lab scripts (`push.sh`, `push-tag.sh`, `record.sh`), these READMEs, and the chapter scripts fixed after the
  chapter was written. `git show chNN` lists them. Tag `ch15` also carries two concurrency fixes that chapter 16
  tells the story of. So a checked-out tag runs as the book shows.

Every output the book quotes is in `results/raw/chNN-*.txt`; the first line names the VM (`jvm-micro*` are
e2-micro, `jvm1` and `jvm2` e2-standard-2, `jvm-c4` the C4). `results/verify/` holds reruns on fresh VMs.

## The chapters

| Ch | Title | Tag | Code | What runs at the end | Reader's VM |
|---|---|---|---|---|---|
| 1 | Why write a JVM | none | `ch01-why/` | HotSpot measured: Hello's 48 ms, 479 classes, 139 + 61 natives | your machine, JDK 21 |
| 2 | The lab | `ch02` | `ch02-lab/` | `cjavap` reads the `magic` field and version of Hello.class for Java 21, 17 and 8 | e2-micro |
| 3 | Class files | `ch03` | `ch03-classfile/` | `cjavap` prints what `javap -v -p` prints, on all 7,633 classes of java.base | e2-micro; all of java.base on e2-standard-2 |
| 4 | An interpreter | `ch04` | `ch04-interpreter/` | `cortado` runs fib(30) and six more programs with HotSpot's output | e2-micro |
| 5 | Objects, arrays and a heap | `ch05` | `ch05-objects/` | objects, arrays and statics on a bump heap with no collector | e2-micro |
| 6 | Calling methods | `ch06` | `ch06-invoke/` | virtual and interface calls, and 13 linkage errors with HotSpot's messages | e2-micro |
| 7 | Exceptions | `ch07` | `ch07-exceptions/` | handlers, unwinding and stack traces; every earlier error thrown for real | e2-micro |
| 8 | Loading and linking | `ch08` | `ch08-loading/` | its own reader of `lib/modules`; all of java.base loaded and linked | e2-micro |
| 9 | The verifier | `ch09` | `ch09-verifier/` | HotSpot's VerifyError word for word; all of java.base verified | e2-micro |
| 10 | Booting java.base | `ch10` | `ch10-boot/` | `System.initPhase1`, then Hello printed through the JDK's own `PrintStream` | e2-micro |
| 11 | invokedynamic and method handles | `ch11` | `ch11-indy/` | string concatenation and lambdas, linked by the JDK's own Java code | e2-micro |
| 12 | Reflection, modules and JNI | `ch12` | `ch12-jni/` | the module graph, the system class loader, a C library through JNI | e2-micro |
| 13 | Garbage collection I: mark and sweep | `ch13` | `ch13-gc/` | Churn's ten million objects collected, against HotSpot's Serial | e2-standard-2 (the Try it run is shown on an e2-micro) |
| 14 | Garbage collection II: generations | `ch14` | `ch14-gengc/` | a copying young generation, a card table, weak, soft and phantom references | e2-standard-2 (the Try it run is shown on an e2-micro) |
| 15 | Threads and monitors | `ch15` | `ch15-threads/` | Java threads as OS threads; the JDK's thread pools print what HotSpot prints | e2-standard-2 |
| 16 | A template JIT | `ch16` | `ch16-template-jit/` | methods compiled to x86-64; 104 programs the same interpreted and compiled | e2-standard-2; spot c4-standard-4 for counters |
| 17 | An optimizing JIT: IR, inlining, deoptimization | `ch17` | `ch17-opt-jit/` | an SSA graph, inlining, deoptimization and OSR; 117 programs the same | e2-standard-2 (a C4 for one stress run) |
| 18 | An optimizing JIT: code quality | `ch18` | `ch18-codegen/` | linear-scan registers, check elimination, intrinsics; the full table against C2 | e2-standard-2; spot c4-standard-4 for counters |
| 19 | Testing a JVM | `ch19` | `ch19-testing/` | a coverage-guided fuzzer, generated programs in seven modes, both verifiers, a jtreg slice; 13 bugs fixed | e2-standard-2 |
| 20 | Spring Boot on cortado | `ch20` | `ch20-spring/` | a Spring Boot app with embedded Tomcat answers `curl`, exploded and as a fat jar with `-jar`; with `-Xjit:opt` it serves 107% of HotSpot's interpreter | e2-standard-2 |
| 21 | What it cost and what it is good for | `ch21` | `ch21-design/` | cortado counted at every tag (49,568 lines, 190 `unsafe` blocks at ch20) and one table against HotSpot; nothing built | none (git and Python 3 on your machine) |

Chapter 1 needs only a JDK 21 on your own machine (macOS, Linux, or Windows with WSL): its commands are `java`,
`javac`, `javap`, `jcmd` and `time` on six small programs. Its scripts, which also use strace, gdb and perf, run
on a lab VM once you have one (`ch01-why/README.md`).

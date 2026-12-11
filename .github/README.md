# A JVM from Scratch in Rust: the code

This is the code for the book **[A JVM from Scratch in Rust](https://leanpub.com/jvmfromscratchinrust)**.
The book builds `cortado`, a Java virtual machine written from scratch in Rust, one layer per chapter: a class
file parser, an interpreter, a heap, class loading and the verifier, the boot of OpenJDK 21's own `java.base`,
invokedynamic and method handles, JNI, two garbage collectors, real OS threads, a template JIT and an optimizing
JIT that write x86-64 machine code. Every chapter ends with something that runs next to HotSpot on the same class
files, so each result can be checked against the reference.

All 21 chapters are out; the last part tests cortado against HotSpot, serves a Spring Boot REST app with it, and
counts what it cost.

Every program here ran on Google Cloud VMs. `results/raw/` holds the outputs the book quotes, and
`results/verify/` holds the reruns on fresh VMs.

## Snapshots

The book grows cortado step by step, so each chapter has its own snapshot: tag `chNN` holds cortado as that
chapter leaves it. `main` holds the latest chapter's.

```
git checkout ch10        # cortado as chapter 10 leaves it: booting the real java.base
```

## What's where

| Folder | Chapter | What it covers |
|---|---|---|
| `code/lab/` | 2 | create, set up, use and delete the lab VMs with `gcloud` |
| `code/cortado/` | all | the JVM itself (a Cargo workspace) |
| `code/ch00-probe/` | 2 | the lab probe that decided how the lab works |
| `code/ch01-why/` | 1 | why write a JVM |
| `code/ch02-lab/` | 2 | the lab |
| `code/ch03-classfile/` | 3 | class files |
| `code/ch04-interpreter/` | 4 | an interpreter |
| `code/ch05-objects/` | 5 | objects, arrays and a heap |
| `code/ch06-invoke/` | 6 | calling methods |
| `code/ch07-exceptions/` | 7 | exceptions |
| `code/ch08-loading/` | 8 | loading and linking, the jimage format |
| `code/ch09-verifier/` | 9 | the verifier |
| `code/ch10-boot/` | 10 | booting java.base |
| `code/ch11-indy/` | 11 | invokedynamic and method handles |
| `code/ch12-jni/` | 12 | reflection, modules and JNI |
| `code/ch13-gc/` | 13 | garbage collection I: mark and sweep |
| `code/ch14-gengc/` | 14 | garbage collection II: generations |
| `code/ch15-threads/` | 15 | threads and monitors |
| `code/ch16-template-jit/` | 16 | a template JIT |
| `code/ch17-opt-jit/` | 17 | an optimizing JIT: IR, inlining, deoptimization |
| `code/ch18-codegen/` | 18 | an optimizing JIT: code quality |
| `code/ch19-testing/` | 19 | testing a JVM: differential testing against HotSpot, fuzzing, jtreg |
| `code/ch20-spring/` | 20 | Spring Boot on cortado: a REST app, fat jar, measured against HotSpot |
| `code/ch21-design/` | 21 | what it cost and what it is good for |
| `code/tools/` | | the script that checks the book's code listings against this code |

Each chapter folder has a README with its commands and expected output; `code/README.md` has the full guide.

## Getting started

What you need on your own computer, and where the book explains it:

- **A terminal and git**, to fetch this code and move between the chapter tags (on macOS, `xcode-select --install`
  brings git).
- **A JDK 21**, only for chapter 1's small programs (`brew install openjdk@21`, or `openjdk-21-jdk-headless` on
  Ubuntu).
- **The `gcloud` command line and a Google Cloud project with billing attached**, to create, reach and delete the
  lab VMs. The free e2-micro covers chapters 2 to 14; later chapters use an e2-standard-2 and a spot C4.
- **No Rust on your computer.** cortado and HotSpot run on x86-64 Ubuntu 24.04 VMs, with Ubuntu's Rust 1.97 and
  OpenJDK 21, which `code/lab/setup-vm.sh` installs.

The book's "Before you start" section walks through all of this from zero (installing `gcloud` and the JDK, the
project, a budget alert, and deleting everything afterwards); chapter 2 builds the lab. In short:

```
git clone https://github.com/allthingssecurity/jvm-from-scratch-in-rust
cd jvm-from-scratch-in-rust/code/lab
gcloud config set project YOUR-PROJECT-ID
./free-vm.sh jvm-micro
```

Chapter 2 of the book walks through the rest. Delete your VMs when you finish a chapter; `code/lab/down.sh` does it.

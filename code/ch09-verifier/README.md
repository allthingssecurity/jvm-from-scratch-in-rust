# Chapter 9: The verifier

Before a method runs, cortado now proves that no instruction can find a value of the wrong type where it expects
one: JVMS 4.10.1's type checker, reading the `StackMapTable` javac writes into every method. The chapter first
shows what five crafted class files do to both JVMs with verification off (corrupt data, crash), then holds the
verifier to two tests: the same `VerifyError` as HotSpot's, word for word, and every class of java.base accepted.
`craft.py` writes the class files javac will not.

**VM:** the free e2-micro. `verify.sh` measures on jvm2, an e2-standard-2.

## Run it

On your machine, in `code/lab/` of tag `ch09`:

```
$ ./push.sh jvm-micro
$ ./on.sh jvm-micro
```

The whole of `code/`: `compile.sh` takes stand-ins and tests from chapters 7 and 8. On the VM:

```
$ cd ~/code/ch09-verifier && ./build.sh && ./run.sh
```

On an e2-standard-2, after the same push and build:

```
$ ./compile.sh
$ ./verify.sh
```

## What you should see

With `-Xverify:none`, `ForgeMain` on cortado prints `100` and `1000000` (a forged reference), and HotSpot stops
with `fatal error: DEBUG MESSAGE: illegal bytecode sequence - method not verified`. Verified, the two agree:

```
== verified: every program on both
same      ForgeMain: 16 lines, exit status 1
...
same: 17, different: 0
...
== all of java.base under cortado's verifier
7633 named, 7633 loaded, 7633 linked, 7633 classes in all
load 634.9 ms, link 667.6 ms
exit status 0
```

`verify.sh` on jvm2: linking java.base takes cortado 31 to 34 ms without verifying and 648 to 673 ms with it;
HotSpot verifies 7,563 java.base classes and skips 70, `Verification failed: 0`.

## Results to compare with, and time

`results/raw/ch09-build-micro.txt`, `ch09-run-micro.txt` (`ch09-run-std2.txt`, `ch09-build-std2.txt` on jvm2),
`ch09-verify-std2.txt`.
`build.sh` after chapter 8's build took 39.5 s on the e2-micro; from nothing it took 205 s on a fresh e2-micro
(`results/verify/ch09-build-jvmv-micro.txt`). The java.base check at the end of `run.sh` takes about 1.3 s of
loading and linking.

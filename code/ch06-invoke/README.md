# Chapter 6: Calling methods

cortado learns the calls where the object decides which method runs: `invokevirtual`, `invokeinterface` and the
rest of `invokespecial`, with `checkcast` and `instanceof`. Behind them are JVMS chapter 5's resolution and
selection rules, vtables and itables so the rules are not applied on every call, default methods and their
conflicts, nest-based access, and the linkage errors a JVM throws when classes compiled at different times no
longer agree. Until chapter 7, cortado stops at an error instead of throwing it.

**VM:** the free e2-micro. `bench.sh` and `profile.sh` measure on jvm2, an e2-standard-2.

## Run it

On your machine, in `code/lab/` of tag `ch06`:

```
$ ./push.sh jvm-micro cortado ch06-invoke
$ ./on.sh jvm-micro
```

On the VM (`run.sh` calls `compile.sh`, and `errors.sh` for the thirteen error programs):

```
$ cd ~/code/ch06-invoke && ./build.sh && ./run.sh
```

On an e2-standard-2, after the same push and build:

```
$ ./compile.sh
$ ./bench.sh
$ ./profile.sh
```

## What you should see

`same: 9, different: 0` for the programs on both JVMs, then cortado's `-Xtrace:vtable` tables and the errors:

```
== CallGone
HotSpot: java.lang.NoSuchMethodError: 'int Lib.gone()'
cortado: java.lang.NoSuchMethodError: 'int Lib.gone()'
-> same
...
== CallSide
...
-> DIFFERENT
```

Eight of the thirteen messages match HotSpot's word for word; three lack only HotSpot's class loader text, the
null call has the first half of HotSpot's message, and `CallSide` differs on purpose: cortado follows the JVMS
(`IncompatibleClassChangeError: Conflicting default methods`), HotSpot's interpreter throws `AbstractMethodError`.
`bench.sh` on jvm2: a static call costs cortado 33.6 ns against 15.4 ns in `java -Xint`, a virtual call 56.3 ns
against 17.5 ns.

## Results to compare with, and time

`results/raw/ch06-build-micro.txt`, `ch06-run-micro.txt` (`ch06-run-std2.txt` and `ch06-build-std2.txt` on jvm2),
`ch06-bench-std2.txt`, `ch06-profile-std2.txt`.
`build.sh` took 130 s on the e2-micro, 54 unit tests included. `bench.sh` runs five programs seven times on two
JVMs: about 80 s on the e2-standard-2.

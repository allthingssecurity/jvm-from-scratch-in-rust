# VM jvmv-std2, e2-standard-2, kernel 7.0.0-1018-gcp, 2026-12-02 00:49 UTC
== tail of ./build.sh, then ./run.sh after the README's push line (./push.sh NAME cortado ch19-testing), tag ch19; captured with on.sh 'tail -12 ~/v19/build.log; cat ~/v19/run.log' while run.sh was in its difftest part (stopped there by the verifier)
      1 test result: ok. 33 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
      1 test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
      1 test result: ok. 70 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.38s
   Compiling libc v0.2.191
   Compiling classfile v0.1.0 (/home/user/code/cortado/classfile)
   Compiling jit v0.1.0 (/home/user/code/cortado/jit)
   Compiling jimage v0.1.0 (/home/user/code/cortado/jimage)
   Compiling vm v0.1.0 (/home/user/code/cortado/vm)
   Compiling cfuzz v0.1.0 (/home/user/code/cortado/cfuzz)
    Finished `release` profile [optimized] target(s) in 1m 15s
-rwxrwxr-x 2 user user 4575112 Dec  2 00:44 target/cov/x86_64-unknown-linux-gnu/release/cfuzz
-rwxrwxr-x 2 user user 3177776 Dec  2 00:42 target/release/cfuzz
== the seeds
error: file not found: ../ch03-classfile/java/Zoo.java
Usage: javac <options> <source files>
use --help for a list of possible options
ch10-boot: javac refused some files
ch11-indy: javac refused some files
ch12-jni: javac refused some files
ch13-gc: javac refused some files
ch14-gengc: javac refused some files
seed class files: 880
== the regression programs, in five modes
regression runs: 15 the same, 0 different
== fuzzing classfile for 60 seconds
target Classfile: 202946 execs in 59 s, 3434 execs/s, 0 worker restarts, 0 fresh workers for memory
corpus 9016, coverage 2814 of 64153 edges, 10 kinds of verdict
unique crashes: 0
== fuzzing jimage for 60 seconds
target Jimage: 33353 execs in 59 s, 564 execs/s, 0 worker restarts, 0 fresh workers for memory
corpus 188, coverage 364 of 64153 edges, 7 kinds of verdict
unique crashes: 0
== fuzzing verify for 60 seconds
target Verify: 85175 execs in 60 s, 1422 execs/s, 0 worker restarts, 4 fresh workers for memory
corpus 2575, coverage 4705 of 64153 edges, 770 kinds of verdict
unique crashes: 0
== fuzzing jit for 60 seconds
target Jit: 75549 execs in 62 s, 1219 execs/s, 0 worker restarts, 4 fresh workers for memory
corpus 2553, coverage 8064 of 64153 edges, 722 kinds of verdict
unique crashes: 0
== the verifier, cortado's against HotSpot's: 200 mutants
class files: 200
  same verdict, same message                   180
  both accept                                   19
  same error, other message                      1
different verdicts (cortado / HotSpot):
-- same error, other message 00186
   cortado: java.lang.VerifyError: Expecting a stackmap frame at branch target 853352 | Location: | P900000$Init2.<clinit>()V @0: goto_w | Reason: | Expected stackmap frame at this location.
   HotSpot: java.lang.VerifyError: Illegal target of jump or branch (bci 0 + offset 853352) | Location: | P900000$Init2.<clinit>()V @0: goto_w | Reason: | Invalid stackmap specification.
== 20 generated programs on HotSpot and on cortado in seven modes
generated 20, javac refused 0

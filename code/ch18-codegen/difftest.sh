#!/bin/sh
# Every program of chapters 4 to 18, run twice on cortado: interpreted
# (-Xint) and with the JIT ($JIT, by default -Xjit:opt,threshold=0,sync,
# which compiles every method with the optimizing JIT at its first call,
# java.base's boot included). What they print, standard error
# included, and how they exit must be the same. $FLAGS go to both runs
# (FLAGS=-Xgc:stress,verify collects at every GC point of every thread).
# Standard input is /dev/null, so no run waits for it. HotSpot is not
# involved: the earlier chapters compare cortado's interpreter with it.
# Usage (on the VM): ./difftest.sh [Class ...]
#   (after ./build.sh and the earlier chapters' compile.sh: ./compile.sh)
cd "$(dirname "$0")"
C=$(pwd)/../cortado/target/release/cortado
JIT=${JIT:--Xjit:opt,threshold=0,sync}
OUT=$(pwd)/out/diff
mkdir -p "$OUT"
C10="Fib IntMath FloatMath Switches Calls Collatz Mandel DivZero Empty \
  Point Shapes Statics Arrays Trees Bounds NullField StoreCheck Virtual \
  Interfaces Casts InitOrder Packages NullCall CastFail ShapeStore \
  CallGone CallCount CallSecret CallThing CallPlain CallTwice CallSize \
  CallInner Catch Finally Resources Unwind Messages Npe Uncaught Overflow \
  InitFail InitCycle InitSuper InitError Uses StopsAt Circle ForgeMain \
  PeekMain UnbornMain MixupMain FalloffMain Hello Strings Classes \
  Throwing Echo Props WordCount"
C11="Concat Concats Lambda Lambdas Streams Handles Records Traces \
  Formatted Condy CondyFails"
C12="Hello Streams Records Formatted Reflect Modules Access Bridge"
C13="Hello Churn Trees Roots Weak Full"
C14="Hello Churn Trees Roots Cache Weak Refs Clean Full Stores"
C15="Hello Counter WaitNotify InitRace SleepGc Clean Pools StreamIter \
  SystemThreads"
C16="Fib Loops Links Spin SuperCall Garbage Vol"
C17="Sum Hierarchy Deopt Retype Flag Count"
C18="Checks Intrinsics"
case "$FLAGS" in
  *stress*)
    # As chapters 14 and 15's stress runs: not the programs whose
    # millions of allocations would each be a verified collection
    # (chapter 16's Links among them).
    C10=$(echo $C10 | tr ' ' '\n' | grep -v -x Trees)
    C13="Hello Weak"; C14="Hello Weak Refs"
    C15="Counter InitRace SleepGc Clean StreamIter"
    C16="Fib SuperCall Vol"; C17="Sum Hierarchy Retype Flag"
    C18="Checks Intrinsics" ;;
esac
same=0 differ=0
# compare DIR CLASSPATH CLASS [ARGS]: both runs, from the chapter's folder.
compare() {
  d=$1 cp=$2 c=$3; shift 3
  (
    cd ../$d || exit
    $C $FLAGS $X -cp $cp $c "$@" < /dev/null > "$OUT/$d-$c.int" 2>&1
    echo "exit status $?" >> "$OUT/$d-$c.int"
    $C $JIT $FLAGS $X -cp $cp $c "$@" < /dev/null > "$OUT/$d-$c.jit" 2>&1
    echo "exit status $?" >> "$OUT/$d-$c.jit"
  )
  if cmp -s "$OUT/$d-$c.int" "$OUT/$d-$c.jit"; then
    same=$((same + 1))
  else
    echo "DIFFERENT $d $c"
    diff "$OUT/$d-$c.int" "$OUT/$d-$c.jit" | head -${DIFFLINES:-10}
    differ=$((differ + 1))
  fi
}
# Only the classes named, if any; else every chapter.
want() { [ -z "$ONLY" ] || echo " $ONLY " | grep -q " $1 "; }
ONLY="$*"
X=
for c in $C10; do
  want $c || continue
  case $c in
    Fib|IntMath|FloatMath|Switches|Calls|Collatz|Mandel|DivZero|Empty) cp=out/c4 ;;
    Point|Shapes|Statics|Arrays|Trees|Bounds|NullField|StoreCheck) cp=out/c5 ;;
    Virtual|Interfaces|Casts|InitOrder|Packages|NullCall|CastFail) cp=out/c6 ;;
    ShapeStore) cp=out/c6 ;;
    Call*) cp=out/v2:out/v1 ;;
    Catch|Finally|Resources|Unwind|Messages|Npe|Uncaught|Overflow) cp=out/c7 ;;
    Init*|Uses|StopsAt) cp=out/c8 ;;
    Circle) cp=out/circle ;;
    *Main) cp=out/crafted ;;
    *) cp=out/tests ;;
  esac
  case $c in Echo) compare ch10-boot $cp:out/hotspot $c one two ;;
    *) compare ch10-boot $cp:out/hotspot $c ;; esac
done
for c in $C11; do
  want $c || continue
  case $c in Condy*) cp=out/condy ;; *) cp=out/tests ;; esac
  compare ch11-indy $cp $c
done
X=-Djava.library.path=out/lib
for c in $C12; do want $c && compare ch12-jni out/tests $c; done
X=-Xmx16m
for c in $C13; do want $c && compare ch13-gc out/tests $c; done
for c in $C14; do want $c && compare ch14-gengc out/tests $c; done
for c in $C15; do
  want $c || continue
  case "$FLAGS:$c" in
    *stress*:WaitNotify) compare ch15-threads out/tests $c 2000 ;;
    *) compare ch15-threads out/tests $c ;;
  esac
done
X=-Xmx16m
for c in $C16; do want $c && compare ch16-template-jit out $c; done
X=
for c in $C17; do
  want $c || continue
  case $c in Count) compare ch17-opt-jit out $c 3000000 ;;
    *) compare ch17-opt-jit out $c ;; esac
done
for c in $C18; do want $c && compare ch18-codegen out $c; done
echo "JIT $JIT $FLAGS: same $same, different $differ"

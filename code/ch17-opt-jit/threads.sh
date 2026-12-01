#!/bin/sh
# Chapter 15's threaded programs and this chapter's Retype and Flag, RUNS
# times each (5 by default) in each JIT mode, every run compared with
# the interpreter's output: optimized code under threads. Modes: HotSpot's
# thresholds with the compiler thread; every method optimized at its
# first call, on the compiler thread; the same, compiled by the thread
# that asks (sync).
# Usage (on the VM): ./threads.sh [RUNS]   (after ./build.sh)
cd "$(dirname "$0")"
C=$(pwd)/../cortado/target/release/cortado
RUNS=${1:-5}
mkdir -p out/threads
total=0 bad=0
run() { # DIR CLASS
  (cd ../$1 && $C $2 -cp out$3 $4 < /dev/null 2>&1; echo "exit status $?")
}
for p in ch15-threads:Counter ch15-threads:WaitNotify ch15-threads:InitRace \
  ch15-threads:SleepGc ch15-threads:Clean ch15-threads:Pools \
  ch15-threads:StreamIter ch15-threads:SystemThreads \
  ch17-opt-jit:Retype ch17-opt-jit:Flag; do
  d=${p%:*} c=${p#*:}
  t=; [ $d = ch15-threads ] && t=/tests
  run $d -Xint "$t" $c > out/threads/$c.int
  for m in -Xjit:opt -Xjit:opt,threshold=0 -Xjit:opt,threshold=0,sync; do
    k=0 same=0
    while [ $k -lt $RUNS ]; do
      run $d $m "$t" $c > out/threads/$c.jit
      if cmp -s out/threads/$c.int out/threads/$c.jit; then
        same=$((same + 1))
      else
        echo "DIFFERENT $c $m run $k"
        diff out/threads/$c.int out/threads/$c.jit | head -6
        bad=$((bad + 1))
      fi
      k=$((k + 1)); total=$((total + 1))
    done
    echo "$c $m: $same of $RUNS the same"
  done
done
echo "threads: $total runs, $bad different"

#!/bin/sh
# What chapter 17's optimizing JIT buys before it allocates registers
# (chapter 18 has the full table): cortado's template JIT against the
# optimizing tier, with and without inlining, and against HotSpot's C1
# and C2, every JVM with a 64 MB heap, HotSpot with the Serial
# collector. Whole runs with hyperfine (one warm-up, five measured) of
# Fib, Loops and Count (one long loop: on-stack replacement, also shown
# without it); then fib(30) and Loops' work once warm (Rounds).
# Measure on an e2-standard-2.
# Usage (on the VM): ./bench.sh [whole|warm]   (after ./build.sh)
cd "$(dirname "$0")"
C=$(pwd)/../cortado/target/release/cortado
J="java -XX:+UseSerialGC -Xmx64m"
WHAT=${1:-all}
fine() { # NAME ARGS...
  n=$1; shift
  hyperfine -N --warmup 1 --runs 5 --style basic \
    --export-markdown out/bench-$n.md \
    -n "cortado -Xjit" "$C -Xjit -Xmx64m -cp out $*" \
    -n "cortado -Xjit:opt" "$C -Xjit:opt -Xmx64m -cp out $*" \
    -n "cortado -Xjit:opt,noinline" \
    "$C -Xjit:opt,noinline -Xmx64m -cp out $*" \
    -n "java -XX:TieredStopAtLevel=1" \
    "$J -XX:TieredStopAtLevel=1 -cp out $*" \
    -n "java -XX:-TieredCompilation" "$J -XX:-TieredCompilation -cp out $*" \
    > /dev/null
  echo "=== $n"
  cat out/bench-$n.md
}
if [ $WHAT = all ] || [ $WHAT = whole ]; then
  for c in Fib Loops Count; do fine $c $c; done
  hyperfine -N --warmup 1 --runs 5 --style basic \
    --export-markdown out/bench-osr.md \
    -n "cortado -Xjit:opt,noosr" "$C -Xjit:opt,noosr -Xmx64m -cp out Count" \
    -n "cortado -Xjit:opt" "$C -Xjit:opt -Xmx64m -cp out Count" > /dev/null
  echo "=== Count with and without OSR"
  cat out/bench-osr.md
fi
if [ $WHAT = all ] || [ $WHAT = warm ]; then
  for v in "$C -Xjit" "$C -Xjit:opt" "$C -Xjit:opt,noinline" \
    "$J -XX:TieredStopAtLevel=1" "$J -XX:-TieredCompilation"; do
    echo "=== Rounds: $v"
    $v -Xmx64m -cp out Rounds
  done
fi

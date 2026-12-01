#!/bin/sh
# cortado's three tiers against HotSpot's three: cortado -Xint against
# java -Xint, the template JIT against C1 (-XX:TieredStopAtLevel=1), the
# optimizing JIT against C2 (-XX:-TieredCompilation), every JVM with a
# 64 MB heap, HotSpot with the Serial collector. Whole runs with
# hyperfine (one warm-up, five measured) of Empty, Fib and Loops; then
# fib(30) and Loops' work once warm (Rounds), also with the optimizing
# JIT's parts turned off: noregs (chapter 17's slots), nopasses (no check
# elimination), noinline. Are We Fast Yet is awfy.sh. Measure on an
# e2-standard-2.
# Usage (on the VM): ./bench.sh [whole|warm]   (after ./build.sh)
cd "$(dirname "$0")"
C=$(pwd)/../cortado/target/release/cortado
J="java -XX:+UseSerialGC -Xmx64m"
WHAT=${1:-all}
fine() { # NAME ARGS...
  n=$1; shift
  hyperfine -N --warmup 1 --runs 5 --style basic \
    --export-markdown out/bench-$n.md \
    -n "cortado -Xint" "$C -Xint -Xmx64m -cp out $*" \
    -n "cortado -Xjit" "$C -Xjit -Xmx64m -cp out $*" \
    -n "cortado -Xjit:opt" "$C -Xjit:opt -Xmx64m -cp out $*" \
    -n "java -Xint" "$J -Xint -cp out $*" \
    -n "java -XX:TieredStopAtLevel=1" \
    "$J -XX:TieredStopAtLevel=1 -cp out $*" \
    -n "java -XX:-TieredCompilation" "$J -XX:-TieredCompilation -cp out $*" \
    > /dev/null
  echo "=== $n"
  cat out/bench-$n.md
}
if [ $WHAT = all ] || [ $WHAT = whole ]; then
  for c in Empty Fib Loops; do fine $c $c; done
fi
if [ $WHAT = all ] || [ $WHAT = warm ]; then
  for v in "$C -Xint" "$C -Xjit" "$C -Xjit:opt" "$C -Xjit:opt,noregs" \
    "$C -Xjit:opt,nopasses" "$C -Xjit:opt,noinline" "$J -Xint" \
    "$J -XX:TieredStopAtLevel=1" "$J -XX:-TieredCompilation"; do
    echo "=== Rounds: $v"
    $v -Xmx64m -cp out Rounds
  done
fi

#!/bin/sh
# Chapter 15's Pools, a test of thread pools, N times on cortado with the
# JIT, each run's output compared with HotSpot's: races show up as runs
# that differ.
# Usage (on the VM): ./pools.sh [N]   (after ./compile.sh)
cd "$(dirname "$0")"
N=${1:-50}
C=$(pwd)/../cortado/target/release/cortado
O=$(pwd)/out
cd ../ch15-threads
java -Xint -XX:+UseSerialGC -Xmx16m -cp out/tests Pools > $O/pools.hotspot 2>&1
same=0
for i in $(seq $N); do
  timeout 120 $C -Xjit -Xmx16m -cp out/tests Pools > $O/pools.cortado 2>&1
  s=$?
  if [ $s = 0 ] && cmp -s $O/pools.hotspot $O/pools.cortado; then
    same=$((same + 1))
  else
    echo "run $i: exit $s"
    diff $O/pools.hotspot $O/pools.cortado | head -5
  fi
done
echo "Pools with -Xjit: $same of $N the same as HotSpot"

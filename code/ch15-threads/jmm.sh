#!/bin/sh
# The store-buffering test (Sb.java) on both JVMs: plain fields, volatile
# ones, and on cortado volatile ones stored without the StoreLoad fence
# (-Xjmm:release). Two threads on two CPUs; (0, 0) is the outcome x86's
# store buffer allows and the Java memory model forbids for volatile.
# Usage (on the VM): ./jmm.sh [rounds]   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
N=${1:-2000}
for f in plain volatile; do
  echo "== HotSpot -Xint, $f"
  java -Xint -XX:+UseSerialGC -cp out/tests Sb $f $N
  echo "== HotSpot (C2), $f"
  java -XX:+UseSerialGC -cp out/tests Sb $f $N
  echo "== cortado, $f"
  $CORTADO -cp out/tests Sb $f $N
done
echo "== cortado -Xjmm:release, volatile"
$CORTADO -Xjmm:release -cp out/tests Sb volatile $N

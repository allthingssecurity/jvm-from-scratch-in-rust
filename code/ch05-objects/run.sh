#!/bin/sh
# Chapter 5: objects, arrays and static fields in cortado, next to
# HotSpot's interpreter; what happens at the edges and when the heap fills.
# Usage (on the VM): ./run.sh   (after ./build.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
HS="java -Xint -XX:+UseSerialGC -cp out/tests:out/hotspot"
CO="$CORTADO -cp out/tests:out/standin"
./compile.sh || exit 1
echo "== every test program on both"
./compare.sh
echo "== Statics: the order of initializers"
tr '\n' ' ' < out/Statics.cortado; echo
echo "== -Xtrace:class,call on Statics (initializers)"
$CO -Xtrace:class,call Statics 2>&1 | grep -E 'class,load|clinit' | head -12
for c in Bounds NullField StoreCheck; do
  echo "== $c"
  $HS $c 2>&1; echo "exit status $?"
  $CO $c 2>&1; echo "exit status $?"
done
echo "== Churn: 10 million objects, none kept"
$HS -Xmx16m -Xlog:gc:file=out/gc.txt Churn | tail -1
echo "HotSpot -Xint -Xmx16m: $(grep -c 'Pause Young' out/gc.txt) collections"
$CO -Xtrace:heap Churn > out/churn.txt 2>&1; echo "exit status $?"
tail -6 out/churn.txt
$CO -Xmx16m -Xtrace:heap Churn 2>&1 | grep -E '^[0-9]|heap' | tail -2
echo "== memory: a 64 MB heap and a 1 GB heap, Point"
for x in 64m 1g; do
  /usr/bin/time -o out/time.txt -f "%M KB max RSS" $CO -Xmx$x Point >/dev/null
  echo "cortado -Xmx$x: $(cat out/time.txt)"
done

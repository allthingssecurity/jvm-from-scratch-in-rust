#!/bin/sh
# Chapter 14: a generational collector in cortado (a copying young
# generation, a card table, references), next to HotSpot's Serial
# collector.
# Usage (on the VM): ./run.sh   (after ./build.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
./compile.sh || exit 1
echo "== the generations of a 16 MB heap"
./sizes.sh
echo "== Churn, 10 million objects, 16 MB: -Xtrace:gc"
$CORTADO -Xms16m -Xmx16m -Xtrace:gc -cp out/tests Churn 2>&1 |
  sed -n '1,3p;$p'
echo "== the same with HotSpot's -Xlog:gc, Serial, -Xint"
java -Xint -XX:+UseSerialGC -Xms16m -Xmx16m -Xlog:gc:file=out/gc.log \
  -cp out/tests Churn > /dev/null
sed -n '1,3p;$p' out/gc.log
echo "== Trees, 16 MB: the long-lived tree is promoted"
$CORTADO -Xms16m -Xmx16m -Xtrace:gc -cp out/tests Trees 2>&1 |
  sed -n '1,8p;$p'
echo "== Cache, 16 MB: young objects stored into an old array"
$CORTADO -Xms16m -Xmx16m -Xtrace:gc -cp out/tests Cache 2>&1 |
  sed -n '1,4p;$p'
echo "== Refs, 16 MB: -Xtrace:gc"
$CORTADO -Xmx16m -Xtrace:gc -cp out/tests Refs 2>&1 | grep -v '^\[gc\] GC'
echo "== this chapter's programs on both, 16 MB heaps"
./compare.sh
echo "== earlier chapters' programs, compared"
./earlier.sh
echo "== and again under -Xgc:stress,verify"
STRESS14="Hello Weak Refs" ./stress.sh

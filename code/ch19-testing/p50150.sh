#!/bin/sh
# P50150's wrong answer, made small (java/regress/NestedSafepoint.java):
# it takes two threads at the right moment, so run COUNT copies, PAR at
# a time, under opt0stress (every method optimized at its first call, a
# collection at every GC point), each with a limit of 120 s, and count
# the outputs that are not HotSpot's.
# Usage (on the VM): ./p50150.sh [COUNT] [PAR] [CORTADO]
cd "$(dirname "$0")"
COUNT=${1:-50} PAR=${2:-8} CO=${3:-../cortado/target/release/cortado}
D=out/p50150
rm -rf $D && mkdir -p $D/cls
javac -d $D/cls java/regress/NestedSafepoint.java || exit 1
java -Xint -XX:+UseSerialGC -Xmx64m -cp $D/cls NestedSafepoint > $D/hotspot
seq 1 "$COUNT" | xargs -P "$PAR" -I{} sh -c "timeout -s KILL 120 $CO \
  -Xjit:opt,threshold=0,sync -Xgc:stress -cp $D/cls NestedSafepoint \
  > $D/run{} 2> $D/err{}"
same=0 differ=0
for i in $(seq 1 "$COUNT"); do
  if cmp -s $D/hotspot $D/run$i; then
    same=$((same + 1))
  else
    differ=$((differ + 1))
  fi
done
echo "NestedSafepoint, $COUNT runs, $PAR at a time: $same as HotSpot," \
  "$differ different"
cat $D/run* | grep -v -x -F -f $D/hotspot | sort | uniq -c
cat $D/err* | grep -E 'panicked|^[a-z].*: ' | sed 's/([0-9]*)//' | sort |
  uniq -c

#!/bin/sh
# Chapter 14's stress run (every earlier program under -Xgc:stress,verify)
# with this chapter's cortado, plus this chapter's thread programs: with
# several threads, every GC point of every thread collects, and every
# collection first stops all the others at safepoints. WaitNotify hands
# over 2,000 numbers instead of 100,000 here, and Pools, whose hundreds
# of thousands of allocations would each be a verified collection, is
# left to compare.sh.
# Usage (on the VM): ./stress.sh   (after ./compile.sh and ../ch14-gengc's)
cd "$(dirname "$0")"
(cd ../ch14-gengc && STRESS14="Hello Weak Refs" ./stress.sh | tail -1)
CORTADO=../cortado/target/release/cortado
same=0 differ=0
for p in Counter "WaitNotify 2000" InitRace SleepGc Clean StreamIter; do
  set -- $p
  java -Xint -XX:+UseSerialGC -cp out/tests "$@" > out/$1.hs-stress 2>&1
  $CORTADO -Xgc:stress,verify -cp out/tests "$@" > out/$1.stress 2>&1
  if cmp -s out/$1.hs-stress out/$1.stress; then
    same=$((same + 1))
  else
    echo "DIFFERENT $p"
    diff out/$1.hs-stress out/$1.stress | head -5
    differ=$((differ + 1))
  fi
done
echo "threads under -Xgc:stress,verify, the same as HotSpot: $same, different: $differ"

#!/bin/sh
# What a lock costs (Locks.java), three runs each: HotSpot's interpreter
# (-Xint -XX:+UseSerialGC) and cortado, one thread taking a lock nobody
# else wants and two threads taking the same lock in turn, on the two
# vCPUs of an e2-standard-2.
# Usage (on the VM): ./locks.sh   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
for i in 1 2 3; do
  echo "== HotSpot -Xint, run $i"
  java -Xint -XX:+UseSerialGC -cp out/tests Locks
  echo "== cortado, run $i"
  $CORTADO -cp out/tests Locks
done

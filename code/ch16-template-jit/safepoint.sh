#!/bin/sh
# Spin: a thread in a compiled loop that neither allocates nor calls,
# while main allocates. -Xtrace:safepoint says how long each young
# collection waited for the other threads to stop, interpreted and
# compiled; then the summary of each run.
# Usage (on the VM): ./safepoint.sh [CORTADO]   (after ./build.sh)
cd "$(dirname "$0")"
C=${1:-../cortado/target/release/cortado}
for o in -Xint -Xjit; do
  echo "== $C $o -Xtrace:safepoint,gc"
  $C $o -Xmx16m -Xtrace:safepoint,gc -cp out Spin > out/spin.txt 2>&1
  echo "exit status $?"
  grep -v "^\[" out/spin.txt
  grep -E "Safepoint" out/spin.txt | sed -n '1,3p'
  grep -E "Safepoint" out/spin.txt | python3 -c '
import sys, statistics as st
t = [int(l.split("Reaching safepoint: ")[1].split(" ns")[0]) for l in sys.stdin]
print("%d safepoints, reaching them took %d to %d ns, median %d ns"
      % (len(t), min(t), max(t), st.median(t)))'
done

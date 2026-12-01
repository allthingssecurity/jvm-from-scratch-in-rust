#!/bin/sh
# Chapter 17: an optimizing JIT for cortado. Everything the chapter
# shows but the long runs (bench.sh, threads.sh, warstories.sh, the
# difftest in its other modes: longjobs.sh and stressjobs.sh). Run it
# on an e2-standard-2.
# Usage (on the VM): ./run.sh   (after ./build.sh)
cd "$(dirname "$0")"
echo "== this chapter's programs on both JVMs"
./compare.sh
echo "== what Flag printed on cortado"
cat out/Flag.cortado
for t in ir hierarchy retype deopt osr; do
  echo "== traces.sh $t"
  ./traces.sh $t
done
echo "== the threaded programs, once in each mode"
./threads.sh 1 | tail -1
echo "== every earlier program, interpreted and optimized"
./difftest.sh | tail -3

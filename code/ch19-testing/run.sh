#!/bin/sh
# Chapter 19: testing cortado. Every tool of the chapter at a reader's
# budget (about 15 minutes on an e2-standard-2): the regression
# programs, each fuzz target for 60 seconds, 200 mutants through both
# verifiers, 20 generated programs in the seven modes without stress
# (under -Xgc:stress the warm-up loop takes minutes). The chapter's full
# runs: fuzzall.sh 600, difftest.sh 50000 500 DIR 25, verifycmp.sh with
# 2,000 mutants, jtreg.py (see their headers).
# Usage (on the VM): ./run.sh   (after ./build.sh)
cd "$(dirname "$0")"
T=${TMPDIR:-/tmp}/ch19
rm -rf "$T" && mkdir -p "$T"
echo "== the seeds"
./seeds.sh "$HOME/seeds"
echo "== the regression programs, in five modes"
./regress.sh | tail -1
for t in classfile jimage verify jit; do
  echo "== fuzzing $t for 60 seconds"
  ./fuzz.sh "$t" 60 "$T/f-$t" "$HOME/seeds/cls" | grep -v '^cfuzz:'
done
echo "== the verifier, cortado's against HotSpot's: 200 mutants"
./verifycmp.sh "$HOME/seeds/cls" 200 "$T/vc" | sed -n '1,8p'
echo "== 20 generated programs on HotSpot and on cortado in seven modes"
./difftest.sh 40000 20 "$T/dt"

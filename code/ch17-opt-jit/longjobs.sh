#!/bin/sh
# The difftest in three modes, one after another, into
# out/log/difftest.txt (stressjobs.sh has the -Xgc:stress,verify runs):
# every method optimized at its first call; the same without inlining;
# and HotSpot's thresholds, templates first, then optimized code.
# Usage (on the VM): nohup ./longjobs.sh > out/longjobs.log 2>&1 &
cd "$(dirname "$0")"
mkdir -p out/log
{
  ./difftest.sh
  JIT=-Xjit:opt,threshold=0,sync,noinline ./difftest.sh
  JIT=-Xjit:opt ./difftest.sh
} > out/log/difftest.txt 2>&1
echo all done

#!/bin/sh
# The difftest in four modes, one after another, into
# out/log/difftest.txt (stressjobs.sh has the -Xgc:stress,verify runs):
# every method optimized at its first call; the same without check
# elimination, and with chapter 17's slots instead of registers; and
# HotSpot's thresholds.
# Usage (on the VM): nohup ./longjobs.sh > out/longjobs.log 2>&1 &
cd "$(dirname "$0")"
mkdir -p out/log
{
  ./difftest.sh
  JIT=-Xjit:opt,threshold=0,sync,nopasses ./difftest.sh
  JIT=-Xjit:opt,threshold=0,sync,noregs ./difftest.sh
  JIT=-Xjit:opt ./difftest.sh
} > out/log/difftest.txt 2>&1
echo all done

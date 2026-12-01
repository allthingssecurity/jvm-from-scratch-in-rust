#!/bin/sh
# The difftest in three modes, one after another, into
# out/log/difftest.txt (stressjobs.sh has the -Xgc:stress,verify runs):
# start it with nohup, then show the log with code/lab/record.sh.
# Usage (on the VM): nohup ./longjobs.sh > out/longjobs.log 2>&1 &
cd "$(dirname "$0")"
mkdir -p out/log
{
  ./difftest.sh
  JIT=-Xjit:threshold=1,sync ./difftest.sh
  JIT=-Xjit ./difftest.sh
} > out/log/difftest.txt 2>&1
echo all done

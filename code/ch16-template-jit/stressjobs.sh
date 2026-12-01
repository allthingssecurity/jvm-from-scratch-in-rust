#!/bin/sh
# The difftest under -Xgc:stress,verify, every method compiled at its
# first call and with the default threshold, into out/log/stress.txt:
# start it with nohup, then show the log with code/lab/record.sh.
# Usage (on the VM): nohup ./stressjobs.sh > out/stressjobs.log 2>&1 &
cd "$(dirname "$0")"
mkdir -p out/log
{
  FLAGS=-Xgc:stress,verify ./difftest.sh
  JIT=-Xjit FLAGS=-Xgc:stress,verify ./difftest.sh
} > out/log/stress.txt 2>&1
echo all done

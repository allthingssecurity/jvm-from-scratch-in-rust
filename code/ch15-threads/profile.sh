#!/bin/sh
# Where cortado's time goes when two threads take one lock in turn
# (Locks, synchronized only): perf, sampling the task clock on both
# vCPUs, on a release build with symbols.
# Usage (on the VM): ./profile.sh   (after ./compile.sh)
cd "$(dirname "$0")"
sudo sysctl -q kernel.perf_event_paranoid=1 kernel.kptr_restrict=0
(cd ../cortado && cargo build -q --profile profiling)
perf record -q -e task-clock -o out/perf.data \
  ../cortado/target/profiling/cortado -cp out/tests Locks 2000000 sync \
  > /dev/null
perf report -i out/perf.data --stdio --no-children --sort symbol \
  2>/dev/null | grep -E '^ +[0-9]' | sed 's/[ -]*$//' | head -14

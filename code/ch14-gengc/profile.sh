#!/bin/sh
# Where a young collection's time goes: perf, sampling the task clock,
# on Churn with a 16 MB heap (35 young collections), keeping the samples
# taken in the collector's functions next to the top of the profile.
# Usage (on the VM): ./profile.sh   (after ./compile.sh)
cd "$(dirname "$0")"
sudo sysctl -q kernel.perf_event_paranoid=1 kernel.kptr_restrict=0
(cd ../cortado && cargo build -q --profile profiling)
perf record -q -F 20000 -e task-clock -o out/perf.data \
  ../cortado/target/profiling/cortado -Xms16m -Xmx16m -cp out/tests Churn \
  > /dev/null
perf report -i out/perf.data --stdio --no-children --sort symbol \
  2>/dev/null | grep -E '^ +[0-9]' | sed 's/[ -]*$//' > out/perf.txt
head -4 out/perf.txt
echo "... the collector's functions:"
grep -E 'vm::gc::|Heap>::(flip|take_dirty|forward|blocks)' out/perf.txt |
  head -8

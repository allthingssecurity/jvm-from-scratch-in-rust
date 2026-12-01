#!/bin/sh
# Where cortado's time goes in Churn with a 16 MB heap: perf, sampling
# the task clock (e2 machines have no hardware counters), on a release
# build with symbols.
# Usage (on the VM): ./profile.sh   (after ./compile.sh)
cd "$(dirname "$0")"
sudo sysctl -q kernel.perf_event_paranoid=1 kernel.kptr_restrict=0
(cd ../cortado && cargo build -q --profile profiling)
perf record -q -e task-clock -o out/perf.data \
  ../cortado/target/profiling/cortado -Xms16m -Xmx16m -cp out/tests Churn \
  > /dev/null
perf report -i out/perf.data --stdio --no-children --sort symbol 2>/dev/null |
  grep -v '^#' | grep -v '^$' | sed 's/[ -]*$//' | head -12

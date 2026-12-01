#!/bin/sh
# Where the time goes in a program run with the JIT: perf samples, with
# compiled methods named from the perf map cortado writes. On an e2
# machine perf samples task-clock; on a machine with a PMU (the C4 of
# counters.sh) EVENT=cycles samples cycles, under a header line naming
# the event and the program.
# Usage (on the VM): ./profile.sh CLASS [ARGS]   (after ./build.sh)
#   on the C4: EVENT=cycles ./profile.sh Fib 30 20
set -e
cd "$(dirname "$0")"
sudo sysctl -q kernel.perf_event_paranoid=1 kernel.kptr_restrict=0
c=$1; shift
(cd ../cortado && cargo build --profile profiling -q)
C=../cortado/target/profiling/cortado
rm -f /tmp/perf-*.map
if [ -n "$EVENT" ]; then echo "== perf record -e $EVENT: $c $*, -Xjit"; fi
perf record -q -e ${EVENT:-task-clock} -o out/perf.data -- \
  $C -Xjit:perfmap -cp out $c "$@" > /dev/null
perf report -i out/perf.data --stdio --no-children --sort symbol 2>/dev/null |
  grep -v "^#" | grep -v "^$" | sed -E 's/[[:space:]]+-[[:space:]]+-[[:space:]]*$//' |
  head -${LINES:-14}

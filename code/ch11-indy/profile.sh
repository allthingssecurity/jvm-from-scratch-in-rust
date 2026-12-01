#!/bin/sh
# Where cortado's time goes while it links Concat's one call site:
# perf (task-clock sampling) on a build with symbols.
# Usage (on the VM): ./profile.sh   (after ./compile.sh; needs sudo for
# perf_event_paranoid, as chapter 4 set it)
cd "$(dirname "$0")"
(cd ../cortado && cargo build --profile profiling -q)
P=../cortado/target/profiling/cortado
sudo sysctl -q kernel.perf_event_paranoid=1
$P -Xtrace:indy -cp out/tests Concat
perf record -q -F 4999 -o out/perf.data $P -cp out/tests Concat \
  > /dev/null 2>&1
perf report -i out/perf.data --sort symbol --stdio 2>/dev/null |
  grep -E '^ +[0-9]' | cut -c1-110 | head -14

#!/bin/sh
# Where the time of a throw goes: perf samples on the CPU clock while
# ThrowDeep runs, on HotSpot's interpreter and on cortado (a build that
# keeps symbols).
# Usage (on the VM): ./profile.sh   (after ./compile.sh)
set -e
cd "$(dirname "$0")"
(cd ../cortado && cargo build --profile profiling -q)
sudo sysctl -q kernel.perf_event_paranoid=1
report() {
  perf report -i out/perf.data --stdio --no-children --sort dso,symbol \
    2>/dev/null | grep -v '^#' | grep -v '^$' | cut -c1-100 | head -12
}
echo "== HotSpot -Xint, ThrowDeep"
perf record -q -e task-clock -F 2000 -o out/perf.data 2>/dev/null \
  java -Xint -XX:+UseSerialGC -cp out/bench:out/hotspot ThrowDeep >/dev/null
report
echo "== cortado, ThrowDeep"
perf record -q -e task-clock -F 2000 -o out/perf.data 2>/dev/null \
  ../cortado/target/profiling/cortado -cp out/bench:out/standin ThrowDeep \
  >/dev/null
report

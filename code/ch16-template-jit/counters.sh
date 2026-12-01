#!/bin/sh
# Hardware counters for cortado's interpreter and template JIT, HotSpot's
# interpreter and C1: cycles, instructions (and so instructions per
# cycle), branches and branch misses, for whole runs of Empty (what
# starting costs), Fib, Loops and three Are We Fast Yet benchmarks.
# Needs a machine with a PMU: a c4-standard-4 created with
# --performance-monitoring-unit=standard.
# Usage (on that VM): ./counters.sh   (after ./build.sh, ./awfy-setup.sh)
cd "$(dirname "$0")"
sudo sysctl -q kernel.perf_event_paranoid=1
C=$(pwd)/../cortado/target/release/cortado
J="java -XX:+UseSerialGC"
E=cycles,instructions,branches,branch-misses
grep -m1 "model name" /proc/cpuinfo
for p in "out Empty" "out Fib" "out Loops" "$HOME/awfy Harness Sieve 10 15" \
  "$HOME/awfy Harness Towers 10 10" "$HOME/awfy Harness Richards 10 1"; do
  set -- $p
  cp=$1; shift
  for v in "$C -Xint" "$C -Xjit" "$J -Xint" "$J -XX:TieredStopAtLevel=1"; do
    echo "== $* on ${v##*/}" | sed 's/-XX:+UseSerialGC -Xmx64m //'
    perf stat -x, -r 3 -e $E $v -Xmx64m -cp $cp "$@" 2>&1 >/dev/null |
      awk -F, '{ printf "%16s %-14s %s\n", $1, $3, $4 }'
  done
done

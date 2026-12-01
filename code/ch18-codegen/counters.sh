#!/bin/sh
# Hardware counters for cortado's two JITs and HotSpot's two compilers:
# cycles, instructions, branches and branch misses for whole runs of
# Fib, Loops and four Are We Fast Yet benchmarks, perf stat -r 3; then
# where compiled fib's and Loops' time goes (perf record, compiled
# methods named from -Xjit:perfmap). Needs a machine with a PMU: a
# c4-standard-4 created with --performance-monitoring-unit=standard.
# Usage (on that VM): ./counters.sh   (after ./build.sh and chapter 16's
#   ./awfy-setup.sh)
cd "$(dirname "$0")"
sudo sysctl -q kernel.perf_event_paranoid=1
C=$(pwd)/../cortado/target/release/cortado
J="java -XX:+UseSerialGC"
E=cycles,instructions,branches,branch-misses
grep -m1 "model name" /proc/cpuinfo
for p in "out Fib" "out Loops" "$HOME/awfy Harness Sieve 10 15" \
  "$HOME/awfy Harness Towers 10 10" "$HOME/awfy Harness Richards 10 1" \
  "$HOME/awfy Harness Mandelbrot 10 500"; do
  set -- $p
  cp=$1; shift
  for v in "$C -Xjit" "$C -Xjit:opt" "$J -XX:TieredStopAtLevel=1" \
    "$J -XX:-TieredCompilation"; do
    echo "== $* on ${v##*/}" | sed 's/-XX:+UseSerialGC //'
    perf stat -x, -r 3 -e $E $v -Xmx64m -cp $cp "$@" 2>&1 >/dev/null |
      awk -F, '{ printf "%16s %-14s %s\n", $1, $3, $4 }'
  done
done
for p in "Fib 30 20" "Loops 20000"; do
  echo "== perf record -e cycles: $p, -Xjit:opt"
  perf record -q -e cycles -o out/perf.data $C -Xjit:opt,perfmap -cp out $p \
    > /dev/null 2>&1
  perf report -i out/perf.data --stdio --no-children --sort sym 2>/dev/null |
    grep -v "^#" | grep -v "^$" | head -8
done

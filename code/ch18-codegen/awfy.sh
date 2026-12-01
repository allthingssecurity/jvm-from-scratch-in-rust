#!/bin/sh
# Are We Fast Yet (the probe's clone, commit 23a67e7, compiled into
# ~/awfy by chapter 16's awfy-setup.sh) on cortado's three tiers and
# HotSpot's three, Serial collector; no -Xmx (the default heap).
# Harness NAME OUTER INNER prints the time of each outer iteration; INNER
# is the suite's own value (rebench.conf), a problem size for CD, Havlak,
# Mandelbrot and NBody and a repeat count for the others, the same for
# every VM. Cold is the first iteration, warm the median of the last 5,
# with their spread; the interpreters run 3 iterations, the compilers 15.
# Measure on an e2-standard-2.
# Usage (on the VM): ./awfy.sh [check] [BENCHMARK...]
#   check: one iteration at a tenth of the repeat counts, cortado only,
#   to see what runs.
cd "$(dirname "$0")" || exit 1
C=$(pwd)/../cortado/target/release/cortado
cd ~/awfy || exit 1
J="java -XX:+UseSerialGC -cp ."
CHECK=; [ "$1" = check ] && { CHECK=1; shift; }
ALL="DeltaBlue:12000 Richards:100 Json:100 CD:250 Havlak:1500 Bounce:1500
List:1500 Mandelbrot:500 NBody:250000 Permute:1000 Queens:1000 Sieve:3000
Storage:1000 Towers:600"
[ $# -gt 0 ] && ALL=$(for b in "$@"; do echo "$ALL" | tr ' ' '\n' | grep "^$b:"; done)
stats() { # reads Harness output: cold, warm (median of the last 5), spread
  python3 -c '
import sys, statistics as st
t = [int(l.split("runtime: ")[1].strip()[:-2]) / 1e3 for l in sys.stdin
     if "runtime: " in l]
if not t: print("FAILED"); sys.exit()
w = t[-5:]
print("%10.1f %10.1f  %8.1f-%-8.1f (%d iterations)"
      % (t[0], st.median(w), min(w), max(w), len(t)))
'
}
printf '%-11s %-13s %10s %10s  %s\n' benchmark vm 'cold ms' 'warm ms' \
  'warm spread'
for e in $ALL; do
  b=${e%:*}; n=${e#*:}
  if [ -n "$CHECK" ]; then
    case $b in CD|Havlak|Mandelbrot|NBody) ;; *) n=$((n / 10)) ;; esac
    for m in -Xint -Xjit -Xjit:opt; do
      printf '%-11s %-13s ' $b "cortado $m"
      timeout 600 $C $m -cp . Harness $b 1 $n 2>&1 | stats
    done
    continue
  fi
  printf '%-11s %-13s ' $b "cortado -Xint"; $C -Xint -cp . Harness $b 3 $n | stats
  printf '%-11s %-13s ' $b "cortado -Xjit"; $C -Xjit -cp . Harness $b 15 $n | stats
  printf '%-11s %-13s ' $b "cortado opt"; $C -Xjit:opt -cp . Harness $b 15 $n | stats
  printf '%-11s %-13s ' $b "java -Xint"; $J -Xint Harness $b 3 $n | stats
  printf '%-11s %-13s ' $b "java C1"
  $J -XX:TieredStopAtLevel=1 Harness $b 15 $n | stats
  printf '%-11s %-13s ' $b "java C2"
  $J -XX:-TieredCompilation Harness $b 15 $n | stats
done

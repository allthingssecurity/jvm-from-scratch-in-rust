#!/bin/sh
# check-run.sh on cortado with -Xtrace:gc,safepoint, then a summary of
# the collections and safepoints, before the first answer and during wrk.
# Usage (on the VM): ./check-trace.sh [cortado flags...]
cd "$(dirname "$0")"
OUT=out/check-trace ./check-run.sh cortado -Xtrace:gc,safepoint "$@" |
  grep -E 'first answer|Requests/sec|exited|spring:'
E=out/check-trace/stderr.txt
echo "== stderr lines by kind"
sed -E 's/^\[([a-z]+)\].*/[\1]/; t; s/.*/(other)/' $E | sort | uniq -c
echo "== safepoints not reached: $(grep -c 'not reached' $E)"
echo "== time to reach a safepoint (ns): count, median, slowest three"
grep -o 'Reaching safepoint: [0-9]*' $E | awk '{print $3}' | sort -n > $E.reach
echo "$(wc -l < $E.reach) safepoints, median $(sed -n "$(( ($(wc -l < $E.reach) + 1) / 2 ))p" $E.reach)," \
  "over 10 ms: $(awk '$1 > 10000000' $E.reach | wc -l)"
tail -3 $E.reach
echo "== other threads stopped, most common counts"
grep -o '[0-9]* other thread(s) stopped' $E | sort | uniq -c | sort -rn | head -5
echo "== gc lines (first 3, last 5)"
grep '^\[gc' $E | head -3 | cut -c1-160
grep '^\[gc' $E | tail -5 | cut -c1-160

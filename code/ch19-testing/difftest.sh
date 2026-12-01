#!/bin/sh
# Differential testing: COUNT programs from cgen, starting at seed FIRST,
# each run on HotSpot -Xint and on cortado in each of one.sh's MODES;
# every STRESS_EVERY-th one also in its STRESS_MODES (a collection at
# every GC point). Two programs run at a time (two CPUs).
# Usage (on the VM): ./difftest.sh FIRST COUNT DIR [STRESS_EVERY]
cd "$(dirname "$0")"
FIRST=$1 COUNT=$2 DIR=$3 EVERY=${4:-0}
# SKIPGEN=1: the programs in DIR are already generated and compiled.
[ -n "$SKIPGEN" ] || ./gen.sh "$FIRST" "$COUNT" "$DIR" || exit 1
start=$(date +%s)
ls "$DIR/cls" | sed -n 's/^\(P[0-9]*\)\.class$/\1/p' | sort -t P -k 2 -n |
  awk -v e="$EVERY" '{ print (e > 0 && substr($1, 2) % e == 0), $1 }' |
  xargs -P 2 -L 1 sh -c '[ "$1" = 1 ] && export STRESS=1; ./one.sh "$0" "$2"' \
    "$DIR" > "$DIR/verdicts.txt"
end=$(date +%s)
V=$DIR/verdicts.txt
echo "programs run: $(wc -l < "$V") in $((end - start)) s"
for m in $(grep -o ' [a-z0-9]*=' "$V" | sort -u | tr -d ' ='); do
  echo "$m: run $(grep -c " $m=" "$V")," \
    "same $(grep -c " $m=same" "$V"), different $(grep -c " $m=DIFF" "$V")"
done
echo "timeouts: $(grep -c TIMEOUT "$V")"
grep -E 'DIFF|TIMEOUT' "$V" | head -50

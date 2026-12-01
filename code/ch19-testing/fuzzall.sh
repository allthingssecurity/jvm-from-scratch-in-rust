#!/bin/sh
# The four fuzz targets, one after the other, SECONDS each, alone on the
# machine; each run's output in OUT/TARGET.log. Start it with nohup.
# Usage (on the VM): nohup ./fuzzall.sh SECONDS OUT > /dev/null 2>&1 &
cd "$(dirname "$0")"
S=$1 OUT=$2
mkdir -p "$OUT"
for t in classfile jimage verify jit; do
  echo "== $t, $S seconds, started $(date -u '+%H:%M UTC')" > "$OUT/$t.log"
  ./fuzz.sh "$t" "$S" "$OUT/$t" "$HOME/seeds/cls" >> "$OUT/$t.log" 2>&1
done
touch "$OUT/done"

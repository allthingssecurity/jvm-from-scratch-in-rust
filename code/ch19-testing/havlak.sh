#!/bin/sh
# Are We Fast Yet's Havlak (chapter 16's ~/awfy) on cortado RUNS times,
# each under a watchdog of LIMIT seconds; a run that hits it gets gdb's
# backtraces of every thread first. With -Xtrace:gc among the flags, the
# full collections of each run are counted. Chapter 19's check of the
# Havlak hang (a full collection that would not promote: Pinned.java).
# Usage (on the VM): ./havlak.sh OUT RUNS LIMIT [cortado flags...]
C=$(cd "$(dirname "$0")" && pwd)/../cortado/target/release/cortado
OUT=$1 RUNS=$2 LIMIT=$3; shift 3
mkdir -p "$OUT"
cd ~/awfy || exit 1
for i in $(seq 1 "$RUNS"); do
  s=$(date +%s)
  $C "$@" -cp . Harness Havlak 15 1500 > "$OUT/run$i.out" 2> "$OUT/run$i.err" &
  pid=$!
  n=0
  while kill -0 $pid 2>/dev/null && [ $n -lt "$LIMIT" ]; do
    sleep 1; n=$((n + 1))
  done
  if kill -0 $pid 2>/dev/null; then
    echo "run $i: HUNG after ${LIMIT}s," \
      "$(grep -c runtime "$OUT/run$i.out") iterations"
    sudo gdb -p $pid -batch -ex 'thread apply all bt 12' \
      > "$OUT/run$i.gdb" 2>&1
    kill -9 $pid; wait $pid 2>/dev/null
  else
    wait $pid; st=$?
    echo "run $i: exit $st, $(grep -c runtime "$OUT/run$i.out") iterations" \
      "in $(( $(date +%s) - s ))s, fulls $(grep -c 'Pause Full' "$OUT/run$i.err")"
  fi
done

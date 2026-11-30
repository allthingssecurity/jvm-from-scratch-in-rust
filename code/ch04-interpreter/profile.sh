#!/bin/sh
# Where cortado's time goes on fib(30): perf samples on the CPU clock
# (e2 machines have no hardware counters), with a build that keeps symbols.
# Usage (on the VM): ./profile.sh   (after ./compile.sh)
set -e
cd "$(dirname "$0")"
(cd ../cortado && cargo build --profile profiling -q)
BIN=../cortado/target/profiling/cortado
CP=out/tests:out/standin
echo "== calls fib(30) makes"
$BIN -Xtrace:call -cp $CP Fib 2>&1 | grep -c 'Fib.fib'
sudo sysctl -q kernel.perf_event_paranoid=1
perf record -q -e task-clock -F 10000 -o out/perf.data $BIN -cp $CP Fib \
  2>/dev/null
echo "== functions"
perf report -i out/perf.data --stdio --no-children --sort symbol 2>/dev/null |
  grep -v '^#' | grep -v '^$' | head -4
echo "== source lines"
perf report -i out/perf.data --stdio --no-children --sort srcline \
  --full-source-path 2>/dev/null | grep -v '^#' | grep -v '^$' |
  sed 's|/usr/src/rustc-[0-9.]*/library/|std: |' | head -16
echo "== the dispatch: the instructions before the hottest indirect jump"
perf annotate -i out/perf.data --stdio --no-source 2>/dev/null > out/annotate.txt
A=$(grep -E 'jmpq? +\*%r' out/annotate.txt | sort -rn | head -1 |
  sed -E 's/^ *[0-9.]+ *: *([0-9a-f]+):.*/\1/')
grep -B12 -E "^ *[0-9.]+ *: *$A:" out/annotate.txt

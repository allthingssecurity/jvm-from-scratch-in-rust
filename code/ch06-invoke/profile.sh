#!/bin/sh
# Where a virtual call's time goes in cortado: perf samples on the CPU
# clock while CallVirtual runs, with a build that keeps symbols.
# Usage (on the VM): ./profile.sh   (after ./compile.sh)
set -e
cd "$(dirname "$0")"
(cd ../cortado && cargo build --profile profiling -q)
BIN=../cortado/target/profiling/cortado
sudo sysctl -q kernel.perf_event_paranoid=1
perf record -q -e task-clock -F 2000 -o out/perf.data \
  $BIN -cp out/bench:out/standin CallVirtual 2>/dev/null
echo "== source lines"
perf report -i out/perf.data --stdio --no-children --sort srcline \
  --full-source-path 2>/dev/null | grep -v '^#' | grep -v '^$' |
  sed 's|/usr/src/rustc-[0-9.]*/library/|std: |' | head -24

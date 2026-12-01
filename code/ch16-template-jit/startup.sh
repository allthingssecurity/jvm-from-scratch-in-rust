#!/bin/sh
# What compiling costs at startup: Hello on cortado interpreted, with the
# JIT at its default threshold, and with every method compiled at its
# first call (sync); and what -Xtrace:jit says about each.
# Usage (on the VM): ./startup.sh   (after ./build.sh)
cd "$(dirname "$0")/../ch10-boot"
C=../cortado/target/release/cortado
hyperfine -N --warmup 1 --runs 5 --style basic \
  -n "cortado -Xint" "$C -Xint -cp out/tests Hello" \
  -n "cortado -Xjit" "$C -Xjit -cp out/tests Hello" \
  -n "cortado -Xjit:threshold=0,sync" \
  "$C -Xjit:threshold=0,sync -cp out/tests Hello" \
  2>&1 | grep -E "Benchmark|Time|Range"
for o in -Xjit -Xjit:threshold=0,sync; do
  echo "== $o -Xtrace:jit, the summary"
  $C $o -Xtrace:jit -cp out/tests Hello 2>&1 | tail -1
done
echo "== the 5 largest methods compiled at threshold 0"
$C -Xjit:threshold=0,sync -Xtrace:jit -cp out/tests Hello 2>&1 |
  grep -E 'bytes of code in' |
  sed -E 's/^.* ([0-9]+) bytes of code.*$/\1 &/' | sort -rn | head -5 |
  cut -d" " -f2-

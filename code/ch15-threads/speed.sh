#!/bin/sh
# What threads cost a single-threaded program: cortado as chapter 14 left
# it (git tag ch14, built in ~/ch14 by ./baseline.sh) and now, on
# chapter 5's Sieve, chapter 4's Fib and chapter 13's Churn; hyperfine,
# one warm-up run and five measured.
# Usage (on the VM): ./speed.sh   (after ./run.sh, which compiles the
#   test programs of ../ch10-boot and ../ch13-gc, and ./baseline.sh)
cd "$(dirname "$0")/../ch10-boot"
CORTADO=../cortado/target/release/cortado
CH14=$HOME/ch14/code/cortado/target/release/cortado
for p in "out/c4:out/hotspot Fib" "out/c5:out/hotspot Sieve" \
  "../ch13-gc/out/tests Churn"; do
  set -- $p
  hyperfine -N --warmup 1 --runs 5 -n "chapter 14 $2" "$CH14 -cp $1 $2" \
    -n "chapter 15 $2" "$CORTADO -cp $1 $2" 2>&1 |
    grep -E "Time|Range|Benchmark"
done

#!/bin/sh
# What one invokedynamic costs at startup: Hello, Concat and Lambda on
# both JVMs (hyperfine, 3 warm-up runs, 20 measured), HotSpot's
# interpreter with the Serial collector, without and with its CDS archive.
# Usage (on the VM): ./time.sh   (after ./compile.sh; on e2-standard-2)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
HS="java -Xint -XX:+UseSerialGC"
for c in Hello Concat Lambda; do
  hyperfine -N --warmup 3 --runs 20 --style basic \
    "$CORTADO -cp out/tests $c" \
    "$HS -Xshare:off -cp out/tests $c" \
    "$HS -cp out/tests $c" 2>&1 | grep -E 'Benchmark|Time'
done

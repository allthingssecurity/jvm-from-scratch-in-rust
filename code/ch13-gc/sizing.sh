#!/bin/sh
# How the heap grows: Full keeps 8 KB arrays until -Xmx is used up,
# starting from -Xms 8m; each collection sets the capacity so that 40%
# to 70% is free. HotSpot's Serial, the same sizes, for comparison.
# Usage (on the VM): ./sizing.sh   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
$CORTADO -Xms8m -Xmx64m -Xtrace:gc -cp out/tests Full 2>&1
java -Xint -XX:+UseSerialGC -Xms8m -Xmx64m -Xlog:gc:file=out/full.log \
  -cp out/tests Full
sed 's/^\[[^]]*\]\[[^]]*\]//' out/full.log

#!/bin/sh
# The generations of a 16 MB heap: HotSpot's Serial collector (its heap
# at exit) and cortado (-Xtrace:gc's first line).
# Usage (on the VM): ./sizes.sh   (after ./compile.sh)
cd "$(dirname "$0")"
java -Xint -XX:+UseSerialGC -Xms16m -Xmx16m \
  -Xlog:gc+heap+exit:file=out/exit.log -cp out/tests Hello > /dev/null
grep -E "def new generation|eden|from|to |tenured" out/exit.log |
  sed 's/^\[[^]]*\]\[[^]]*\]\[[^]]*\] *//; s/ \[0x.*//'
../cortado/target/release/cortado -Xms16m -Xmx16m -Xtrace:gc \
  -cp out/tests Hello 2>&1 | grep heap:

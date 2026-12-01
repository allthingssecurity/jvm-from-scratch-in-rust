#!/bin/sh
# When each JVM compiles: cortado's -Xtrace:jit next to HotSpot's
# -XX:+PrintCompilation and -XX:+PrintTieredEvents with C1 only, for Fib
# (calls) and Loops (calls and a loop).
# Usage (on the VM): ./tiers.sh   (after ./build.sh)
cd "$(dirname "$0")"
C=../cortado/target/release/cortado
J="java -XX:+UseSerialGC -XX:TieredStopAtLevel=1"
for p in Fib Loops; do
  echo "== cortado -Xjit -Xtrace:jit $p"
  $C -Xjit -Xtrace:jit -cp out $p 2>&1 | grep -E "$p::|methods compiled|^[0-9]"
  echo "== java -XX:TieredStopAtLevel=1 -XX:+PrintCompilation $p"
  $J -XX:+PrintCompilation -cp out $p | grep -E "$p::|^[0-9]+$"
  echo "== java -XX:TieredStopAtLevel=1 -XX:+PrintTieredEvents $p"
  # The first two events of the program's own methods, then each
  # compile and the event just before it.
  $J -XX:+PrintTieredEvents -cp out $p | grep -E "\[$p\." |
    sed -E 's/ queues=.*total=/ total=/; s/ mdo=.*//; s/ queues=.*//' |
    awk 'NR <= 2 { print; next }
      /compile/ { if (prev != "" && !shown) print "..."; if (prev != "") print prev;
                  print; prev = ""; shown = 1; next }
      { prev = $0; shown = 0 }'
done

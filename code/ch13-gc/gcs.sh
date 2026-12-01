#!/bin/sh
# Collections, pauses and time: HotSpot's interpreter with the Serial
# collector against cortado's mark and sweep, both with -Xms and -Xmx at
# the same size (16 MB unless SIZE says otherwise), 3 runs each.
# Usage (on the VM): ./gcs.sh   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
S=${SIZE:-16m}
# The GC lines of a log: their count, the sum and the largest pause.
pauses() {
  # ms += 0: after sub() ms is a string, and awk would compare strings
  # ("9.1" > "19.2").
  awk '/Pause/ { n++; ms = $NF; sub("ms", "", ms); ms += 0; t += ms;
         if (ms > m) m = ms }
       END { printf "%4d GCs, %8.1f ms in all, longest %6.2f ms",
             n, t, m }' "$1"
}
printf '%-6s %-8s %s\n' program JVM "collections and pauses; elapsed"
for p in Churn Trees Roots; do
  for i in 1 2 3; do
    /usr/bin/time -f %e -o out/t.txt java -Xint -XX:+UseSerialGC -Xms$S \
      -Xmx$S -Xlog:gc:file=out/hs.log -cp out/tests $p > /dev/null
    printf '%-6s %-8s %s; %s s\n' $p HotSpot "$(pauses out/hs.log)" \
      "$(cat out/t.txt)"
    /usr/bin/time -f %e -o out/t.txt $CORTADO -Xms$S -Xmx$S -Xtrace:gc \
      -cp out/tests $p 2> out/co.log > /dev/null
    printf '%-6s %-8s %s; %s s\n' $p cortado "$(pauses out/co.log)" \
      "$(cat out/t.txt)"
  done
done

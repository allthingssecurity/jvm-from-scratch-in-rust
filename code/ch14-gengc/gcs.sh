#!/bin/sh
# Collections, pauses and time for the allocation-heavy programs:
# HotSpot's interpreter (-Xint) with the Serial, Parallel and G1
# collectors, cortado as chapter 13 left it (mark and sweep, built in
# ~/ch13 by ./baseline.sh) and cortado now, all with -Xms and -Xmx at the
# same size (16 MB unless SIZE says otherwise), 3 runs each.
# Usage (on the VM): ./gcs.sh   (after ./compile.sh and ./baseline.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
CH13=$HOME/ch13/code/cortado/target/release/cortado
S=${SIZE:-16m}
# The pause lines of a log: young and full, the sum, the largest pause.
pauses() {
  # ms += 0: after sub() ms is a string, and awk would compare strings
  # ("9.1" > "19.2").
  awk '/Pause/ { if (/Full/) f++; else y++; ms = $NF; sub("ms", "", ms);
         ms += 0; t += ms; if (ms > m) m = ms }
       END { printf "%4d young %3d full, %7.1f ms in all, longest %6.2f ms",
             y, f, t, m }' "$1"
}
row() {
  /usr/bin/time -f %e -o out/t.txt "$@" > /dev/null 2> out/err.log
}
printf '%-6s %-9s %s\n' program JVM "collections and pauses; elapsed"
for p in ${PROGRAMS:-Churn Trees Roots Cache}; do
  for i in 1 2 3; do
    for gc in Serial Parallel G1; do
      row java -Xint -XX:+Use${gc}GC -Xms$S -Xmx$S \
        -Xlog:gc:file=out/hs.log -cp out/tests $p
      printf '%-6s %-9s %s; %s s\n' $p $gc "$(pauses out/hs.log)" \
        "$(cat out/t.txt)"
    done
    row $CH13 -Xms$S -Xmx$S -Xtrace:gc -cp out/tests $p
    printf '%-6s %-9s %s; %s s\n' $p ch13 "$(pauses out/err.log)" \
      "$(cat out/t.txt)"
    row $CORTADO -Xms$S -Xmx$S -Xtrace:gc -cp out/tests $p
    printf '%-6s %-9s %s; %s s\n' $p cortado "$(pauses out/err.log)" \
      "$(cat out/t.txt)"
  done
done

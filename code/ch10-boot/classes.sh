#!/bin/sh
# The classes Hello loads, on both JVMs: HotSpot without its CDS archive
# (-Xshare:off), so that every class is loaded from lib/modules as
# cortado loads them. -Xlog:startuptime (HotSpot) and
# -Xtrace:startuptime (cortado) mark where the java.lang phase, which
# ends with System.initPhase1, ends.
# Usage (on the VM): ./classes.sh   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
java -Xshare:off -Xint -XX:+UseSerialGC \
  -Xlog:class+load,startuptime:file=out/hs-classes.txt \
  -cp out/tests Hello > /dev/null
$CORTADO -Xtrace:class+load,startuptime -cp out/tests Hello \
  2> out/co-classes.txt > /dev/null
list() {
  sed -n -e 's/.*\[class,load *\] \([^ ]*\) source.*/\1/p' \
    -e 's/.*startuptime *\] \(Initialize java.lang classes\).*/-- \1/p' "$1"
}
list out/hs-classes.txt > out/hs-cl.txt
list out/co-classes.txt > out/co-cl.txt
for j in hs co; do
  end=$(grep -n '^-- ' out/$j-cl.txt | cut -d: -f1)
  head -$((end - 1)) out/$j-cl.txt | sort > out/$j-phase.txt
  grep -v '^-- ' out/$j-cl.txt | sort > out/$j-all.txt
done
echo "classes loaded    by the end of initPhase1   in all"
echo "HotSpot           $(wc -l < out/hs-phase.txt)                        \
$(wc -l < out/hs-all.txt)"
echo "cortado           $(wc -l < out/co-phase.txt)                        \
$(wc -l < out/co-all.txt)"
echo "loaded by both by the end of initPhase1: \
$(comm -12 out/hs-phase.txt out/co-phase.txt | wc -l)"
echo "== by the end of initPhase1, HotSpot only:"
comm -23 out/hs-phase.txt out/co-phase.txt | sed 's/^/  /'
echo "== by the end of initPhase1, cortado only:"
comm -13 out/hs-phase.txt out/co-phase.txt | sed 's/^/  /'
echo "== after initPhase1, HotSpot only, by package:"
comm -23 out/hs-all.txt out/co-all.txt | sed 's/\.[^.]*$//' | sort |
  uniq -c | sort -rn | head -12
echo "== after initPhase1, cortado only:"
comm -13 out/hs-all.txt out/co-all.txt | comm -23 - out/co-phase.txt |
  sed 's/^/  /'

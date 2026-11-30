#!/bin/sh
# The natives Hello's boot reaches, on both JVMs. HotSpot's are logged by
# -Xlog:jni+resolve (what -verbose:jni turns on): "Registering" for each
# method a class binds in bulk with RegisterNatives (and for Object's,
# which HotSpot binds itself), "Dynamic-linking" for one found by name
# the first time it is called. -Xlog:startuptime in the same file marks
# where HotSpot's java.lang phase (initPhase1 included) ends. cortado's
# -Xtrace:natives prints each native the first time it is called.
# Usage (on the VM): ./natives.sh   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
java -Xshare:off -Xint -XX:+UseSerialGC \
  -Xlog:jni+resolve=debug,startuptime:file=out/hs-natives.txt \
  -cp out/tests Hello > /dev/null
# One line per native, in order, and a marker for the end of the phase.
sed -n -e 's/.*Registering JNI native method \(.*\)\]$/R \1/p' \
  -e 's/.*Dynamic-linking native method \(.*\) \.\.\. JNI\]$/L \1/p' \
  -e 's/.*startuptime *\] \(Initialize java.lang classes\).*/-- \1/p' \
  out/hs-natives.txt > out/hs-list.txt
$CORTADO -Xtrace:natives -cp out/tests Hello 2>&1 >/dev/null |
  sed -n 's/^\[natives\] [0-9]* \([^(]*\)(.*/\1/p' > out/co-list.txt
end=$(grep -n '^-- ' out/hs-list.txt | head -1 | cut -d: -f1)
head -$((end - 1)) out/hs-list.txt > out/hs-phase.txt
echo "HotSpot, whole run: $(grep -c '^R ' out/hs-list.txt) registered, \
$(grep -c '^L ' out/hs-list.txt) linked by name"
echo "HotSpot, up to the end of 'Initialize java.lang classes': \
$(grep -c '^R ' out/hs-phase.txt) registered, \
$(grep -c '^L ' out/hs-phase.txt) linked by name"
echo "cortado, whole run: $(wc -l < out/co-list.txt) called"
cut -c3- out/hs-list.txt | sort > out/hs-names.txt
sort out/co-list.txt > out/co-names.txt
echo "cortado's natives that HotSpot binds too: \
$(comm -12 out/hs-names.txt out/co-names.txt | wc -l)"
echo "cortado's natives that HotSpot does not bind:"
comm -13 out/hs-names.txt out/co-names.txt | sed 's/^/  /'
echo "== linked by name, in order: HotSpot (java.lang phase) | cortado"
grep '^L ' out/hs-phase.txt | cut -c3- > out/hs-linked.txt
grep -v -x -f out/hs-names.txt out/co-list.txt > /dev/null
grep -x -F -f out/hs-linked.txt out/co-list.txt > out/co-linked.txt
paste -d '|' out/hs-linked.txt out/co-linked.txt |
  awk -F'|' '{ printf "%-58s %s\n", $1, $2 }'

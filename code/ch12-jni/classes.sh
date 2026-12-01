#!/bin/sh
# The classes Hello loads on both JVMs, now that cortado runs initPhase2
# (the module graph) and initPhase3 (the system class loader) and loads
# Hello through the JDK's application class loader. HotSpot runs with
# -Xshare:off, so it too loads every class from lib/modules.
# Usage (on the VM): ./classes.sh   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
java -Xshare:off -Xint -XX:+UseSerialGC \
  -Xlog:class+load:file=out/hs-classes.txt -cp out/tests Hello > /dev/null
$CORTADO -Xtrace:class+load -cp out/tests Hello 2> out/co-classes.txt \
  > /dev/null
sed -n 's/.*\[class,load *\] \([^ ]*\) source.*/\1/p' out/hs-classes.txt |
  sort > out/hs-all.txt
sed -n 's/^\[class,load\] \([^ ]*\) source.*/\1/p' out/co-classes.txt |
  sort > out/co-all.txt
echo "classes loaded: HotSpot $(wc -l < out/hs-all.txt), \
cortado $(wc -l < out/co-all.txt), both $(comm -12 out/hs-all.txt \
out/co-all.txt | wc -l)"
echo "== HotSpot only, by package"
comm -23 out/hs-all.txt out/co-all.txt | sed 's/\.[^.]*$//' | sort |
  uniq -c | sort -rn | head -10
echo "== cortado only"
comm -13 out/hs-all.txt out/co-all.txt | sed 's/^/  /'
echo "== where Hello came from"
grep ' Hello source' out/hs-classes.txt | sed 's/^\[[^]]*\]\[[^]]*\]//'
grep ' Hello source' out/co-classes.txt

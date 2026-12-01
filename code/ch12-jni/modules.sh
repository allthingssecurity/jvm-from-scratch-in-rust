#!/bin/sh
# The boot layer's modules as each JVM defines them: HotSpot's
# -Xlog:module+load and cortado's -Xtrace:module, in order.
# Usage (on the VM): ./modules.sh   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
java -Xshare:off -Xint -XX:+UseSerialGC \
  -Xlog:module+load:file=out/hs-modules.txt -cp out/tests Hello > /dev/null
$CORTADO -Xtrace:module -cp out/tests Hello 2> out/co-modules.txt \
  > /dev/null
java -Xshare:off -Xint -XX:+UseSerialGC \
  -Xlog:module+load:file=out/hs-modules2.txt -cp out/tests Hello > /dev/null
sed 's/^\[[^]]*\]\[[^]]*\]//' out/hs-modules.txt > out/hs-mod.txt
sed 's/^\[[^]]*\]\[[^]]*\]//' out/hs-modules2.txt > out/hs-mod2.txt
echo "modules defined: HotSpot $(wc -l < out/hs-mod.txt), \
cortado $(wc -l < out/co-modules.txt)"
sort out/hs-mod.txt > out/hs-mod.sorted
sort out/co-modules.txt > out/co-mod.sorted
if cmp -s out/hs-mod.sorted out/co-mod.sorted; then
  echo "the same modules and locations"
else
  diff out/hs-mod.sorted out/co-mod.sorted | head
fi
echo "the second module HotSpot defines, in two runs:"
sed -n 2p out/hs-mod.txt; sed -n 2p out/hs-mod2.txt
head -3 out/co-modules.txt
echo "..."
grep -E ' (java.sql|jdk.localedata) ' out/co-modules.txt

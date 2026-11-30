#!/bin/sh
# Chapter 9: cortado's verifier. Crafted class files on both JVMs with
# verification off, where they corrupt or crash, and on (the default),
# where both refuse them with the same VerifyError; the checks outside
# the code; earlier chapters' programs under the verifier; java.base.
# Usage (on the VM): ./run.sh   (after ./build.sh)
cd "$(dirname "$0")"
R=../cortado/target/release
J=/usr/lib/jvm/java-21-openjdk-amd64
CORTADO="$R/cortado --patch-module java.base=out/lang"
HS="java -Xint -XX:+UseSerialGC"
./compile.sh || exit 1
for c in ForgeMain PeekMain UnbornMain MixupMain FalloffMain; do
  echo "== $c, not verified: cortado -Xverify:none"
  $CORTADO -Xverify:none -cp out/crafted:out/standin $c > out/$c.co 2>&1
  status=$?
  head -4 out/$c.co
  echo "exit status $status"
  echo "== $c, not verified: java -Xverify:none"
  $HS -Xverify:none -XX:ErrorFile=out/hs_err_%p.log \
    -XX:-CreateCoredumpOnCrash -cp out/crafted:out/hotspot $c > out/$c.none 2>&1
  status=$?
  grep -v 'deprecated in JDK 13' out/$c.none | head -6
  echo "exit status $status"
done
echo "== verified: every program on both"
./compare.sh
echo "== ForgeMain on cortado"
cat out/ForgeMain.cortado
echo "== MixupMain on cortado"
cat out/MixupMain.cortado
echo "== a final method overridden, a final class extended"
for c in FinalMain HeirMain; do
  $HS -cp out/final2:out/final1:out/hotspot $c 2>&1 | head -2
  $CORTADO -cp out/final2:out/final1:out/standin $c 2>&1
done
echo "== -Xlog:class+init and -Xtrace:class+init: verification, ForgeMain"
$HS -Xlog:class+init=info:file=out/forge-init.txt -cp out/crafted:out/hotspot \
  ForgeMain > /dev/null 2>&1
grep -E "verification for: (ForgeMain|Account|Forge|Out)$|Initializing '(ForgeMain|Account|Forge|Out)'" \
  out/forge-init.txt | sed -e 's/^\[[^]]*\]\[[^]]*\]//' -e 's/ (0x[0-9a-f]*)//'
$CORTADO -Xtrace:class+init -cp out/crafted:out/standin ForgeMain 2>&1 |
  grep 'class,init'
echo "== the same programs with -Xverify:all (java.base's classes verified too)"
FLAGS=-Xverify:all ./compare.sh InitFail Uses Catch Npe Resources
echo "== all of java.base under cortado's verifier"
$R/cjimage list $J/lib/modules | sed -n '/^Module: java.base$/,/^$/p' |
  grep '\.class$' | grep -v module-info |
  sed 's/^    //; s/\.class$//; s|/|.|g' > out/base.txt
$R/cortado -Xverify:all -Xload:out/base.txt
echo "exit status $?"

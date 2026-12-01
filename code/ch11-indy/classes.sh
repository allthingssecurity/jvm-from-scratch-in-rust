#!/bin/sh
# What invokedynamic costs in classes: Hello, Concat and Lambda on both
# JVMs (HotSpot with -Xshare:off, so it loads every class as cortado
# does), the classes each loads, how many it spun at run time (hidden
# classes), and what one "a" + x or one lambda adds to Hello.
# Usage (on the VM): ./classes.sh   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
printf '%-8s %-8s %8s %8s %8s\n' program JVM classes hidden added
for c in Hello Concat Lambda; do
  java -Xshare:off -Xint -XX:+UseSerialGC \
    -Xlog:class+load:file=out/hs-$c.txt -cp out/tests $c > /dev/null
  sed -n 's/.*\[class,load *\] \([^ ]*\) source.*/\1/p' out/hs-$c.txt \
    > out/hs-$c.cl
  $CORTADO -Xtrace:class+load -cp out/tests $c 2>&1 >/dev/null |
    sed -n 's/^\[class,load\] \([^ ]*\) source.*/\1/p' > out/co-$c.cl
  for j in hs co; do
    n=$(wc -l < out/$j-$c.cl)
    h=$(grep -c '/0x' out/$j-$c.cl)
    sed 's|/0x.*|/0x...|' out/$j-$c.cl | sort > out/$j-$c.sorted
    added=$(comm -13 out/$j-Hello.sorted out/$j-$c.sorted 2>/dev/null |
      wc -l)
    [ $c = Hello ] && added=-
    name=HotSpot; [ $j = co ] && name=cortado
    printf '%-8s %-8s %8s %8s %8s\n' $c $name $n $h $added
  done
done
echo "== the classes Concat adds to Hello, on both (hidden ones as /0x...)"
comm -13 out/hs-Hello.sorted out/hs-Concat.sorted > out/hs-concat-added
comm -13 out/co-Hello.sorted out/co-Concat.sorted > out/co-concat-added
echo "both: $(comm -12 out/hs-concat-added out/co-concat-added | wc -l), \
HotSpot only: $(comm -23 out/hs-concat-added out/co-concat-added | wc -l), \
cortado only: $(comm -13 out/hs-concat-added out/co-concat-added | wc -l)"
comm -13 out/hs-concat-added out/co-concat-added > out/co-only
echo "of cortado's, loaded by HotSpot's Hello already (initPhase2 and 3): \
$(comm -12 out/co-only out/hs-Hello.sorted | wc -l)"
comm -23 out/co-only out/hs-Hello.sorted | sed 's/^/  not: /'
echo "== the classes Lambda adds to Hello, on both"
comm -13 out/hs-Hello.sorted out/hs-Lambda.sorted > out/hs-lambda-added
comm -13 out/co-Hello.sorted out/co-Lambda.sorted > out/co-lambda-added
comm -13 out/hs-lambda-added out/co-lambda-added > out/co-only
echo "both: $(comm -12 out/hs-lambda-added out/co-lambda-added | wc -l), \
HotSpot only: $(comm -23 out/hs-lambda-added out/co-lambda-added | wc -l), \
cortado only: $(wc -l < out/co-only), of which HotSpot's Hello had \
$(comm -12 out/co-only out/hs-Hello.sorted | wc -l)"
comm -23 out/hs-lambda-added out/co-lambda-added | sed 's/^/  HotSpot only: /'
comm -23 out/co-only out/hs-Hello.sorted | sed 's/^/  cortado only, not in HotSpot Hello: /'
echo "== the hidden classes, on both"
for c in Concat Lambda; do
  grep '/0x' out/hs-$c.cl | sed "s/^/HotSpot $c: /"
  grep '/0x' out/co-$c.cl | sed "s/^/cortado $c: /"
done

#!/bin/sh
# Chapter 8: cortado reads lib/modules with its own jimage reader, loads
# java.base from it with a boot class loader, and links and initializes
# classes as JVMS chapter 5 says. Each part next to HotSpot's.
# Usage (on the VM): ./run.sh   (after ./build.sh)
cd "$(dirname "$0")"
R=../cortado/target/release
J=/usr/lib/jvm/java-21-openjdk-amd64
CORTADO="$R/cortado --patch-module java.base=out/lang"
HS="java -Xint -XX:+UseSerialGC"
./compile.sh || exit 1
echo "== jimage info and cjimage info"
jimage info $J/lib/modules > out/info.jimage
$R/cjimage info $J/lib/modules > out/info.cjimage
cat out/info.cjimage
cmp out/info.jimage out/info.cjimage && echo "same as jimage info"
echo "== jimage list and cjimage list"
jimage list $J/lib/modules > out/list.jimage
$R/cjimage list $J/lib/modules > out/list.cjimage
wc -l < out/list.cjimage
cmp out/list.jimage out/list.cjimage && echo "same as jimage list"
echo "java.base classes: $(sed -n '/^Module: java.base$/,/^$/p' out/list.cjimage |
  grep -c '\.class$')"
echo "== java.lang.Object: cjimage get and jimage extract"
$R/cjimage get $J/lib/modules /java.base/java/lang/Object.class | sha256sum
jimage extract --include 'regex:.*/java/lang/Object\.class' --dir out/x \
  $J/lib/modules
sha256sum < out/x/java.base/java/lang/Object.class
echo "== cjavap --module java.base java.lang.Object (first lines)"
$R/cjavap --module java.base java.lang.Object | head -5
echo "== every test program on both"
./compare.sh
echo "== chapters 4 and 5's programs"
./compare.sh Calls Collatz Fib FloatMath IntMath Switches DivZero \
  Point Shapes Statics Arrays Bounds NullField StoreCheck
echo "== chapter 6's errors, with loader text on both"
./compare.sh CallSecret CallInner CastFail
echo "== InitFail on cortado"
cat out/InitFail.cortado
echo "== InitSuper on cortado"
cat out/InitSuper.cortado
echo "== Uses on cortado"
cat out/Uses.cortado
echo "== CastFail and CallSecret on cortado"
cat out/CastFail.cortado out/CallSecret.cortado
echo "== InitCycle: HotSpot -Xlog:class+load,class+init (after main's class)"
$HS -Xshare:off -Xlog:class+load,class+init:file=out/initcycle.txt \
  -cp out/tests:out/hotspot InitCycle > /dev/null
sed -n '/InitCycle source/,$p' out/initcycle.txt | grep -v verification |
  sed -e 's/^\[[^]]*\]\[[^]]*\]//' -e 's/ (0x[0-9a-f]*)//'
echo "== InitCycle: cortado -Xtrace:class+load,class+init"
$CORTADO -Xtrace:class+load,class+init -cp out/tests:out/standin InitCycle 2>&1
echo "== Uses: the classes cortado loads"
$CORTADO -Xtrace:class+load -cp out/tests:out/standin Uses 2>&1 |
  grep 'class,load'
echo "== StopsAt on HotSpot and on cortado"
$HS -cp out/tests:out/hotspot StopsAt
$CORTADO -cp out/tests:out/standin StopsAt 2>&1
echo "exit status $?"
echo "== Circle on HotSpot and on cortado"
$HS -cp out/circle:out/hotspot Circle 2>&1 | head -3
$CORTADO -cp out/circle:out/standin Circle 2>&1
echo "exit status $?"
echo "== the classes HotSpot resolves first, on both"
./vmclasses.sh
$R/cortado -Xtrace:class+load -Xload:vmclasses.txt 2> out/vm.cortado
java -Xshare:off -Xint -XX:+UseSerialGC -Xlog:class+load:file=out/vm.log \
  -version 2> /dev/null
sed -n 's/^\[class,load\] //p' out/vm.cortado > out/vm.cortado.txt
sed 's/^\[[^]]*\]\[[^]]*\]\[[^]]*\] //' out/vm.log |
  head -$(wc -l < out/vm.cortado.txt) > out/vm.hotspot.txt
echo "cortado loaded $(wc -l < out/vm.cortado.txt) classes"
diff out/vm.hotspot.txt out/vm.cortado.txt
sort out/vm.hotspot.txt > out/a; sort out/vm.cortado.txt > out/b
cmp out/a out/b && echo "the same classes, in a different order"
echo "== without --patch-module: the JDK's own Throwable"
$R/cortado -cp out/tests:out/standin InitFail 2>&1
echo "exit status $?"

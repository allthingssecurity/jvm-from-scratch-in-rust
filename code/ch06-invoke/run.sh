#!/bin/sh
# Chapter 6: virtual and interface calls in cortado, next to HotSpot's
# interpreter: the same answers, the tables behind them, and the errors.
# Usage (on the VM): ./run.sh   (after ./build.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
HS="java -Xint -XX:+UseSerialGC"
CO="$CORTADO -cp out/tests:out/standin"
./compile.sh || exit 1
echo "== the calls in Interfaces.main (javap -c)"
javap -c -cp out/tests Interfaces | grep invoke | grep -v Out.println
echo "== every test program on both"
./compare.sh
echo "== -Xtrace:vtable: Puppy, p1.Mid, Sq and Both"
# The lines of the classes named: from "[vtable] Name:" to the next class.
show() {
  awk -v want=" $* " '/table\] [^ ]/ { on = index(want, " " $2 " ") } on'
}
$CO -Xtrace:vtable Virtual 2>&1 >/dev/null | show Puppy:
$CO -Xtrace:vtable Packages 2>&1 >/dev/null | show p1/Mid:
$CO -Xtrace:vtable Interfaces 2>&1 >/dev/null | show Sq: Both:
echo "== Virtual compiled for Java 10 and for Java 21"
javap -c -p -cp out/old Dog 'Virtual$Spy' | grep -E 'bark|peek|access'
javap -c -p -cp out/tests Dog 'Virtual$Spy' | grep -E 'bark|peek'
$HS -cp out/old:out/hotspot Virtual > out/old.hotspot 2>&1
$CORTADO -cp out/old:out/standin Virtual > out/old.cortado 2>&1
cmp out/old.hotspot out/old.cortado && echo "same output, Java 10 classes"
echo "== errors"
./errors.sh
echo "== nest hosts: HotSpot -Xlog:class+nestmates=trace and cortado"
V2=out/v2:out/v1
$HS -Xlog:class+nestmates=trace:file=out/nest.txt -cp $V2:out/hotspot \
  CallInner > /dev/null 2>&1
grep 'Outer' out/nest.txt | sed 's/^\[[^]]*\]\[[^]]*\]\[[^]]*\] //'
$CORTADO -Xtrace:nest -cp $V2:out/standin CallInner 2>&1 |
  grep nestmates
$CO -Xtrace:nest Virtual 2>&1 | grep nestmates
echo "== the conflict: HotSpot -Xlog:defaultmethods=debug and cortado"
$HS -Xlog:defaultmethods=debug:file=out/dm.txt -cp $V2:out/hotspot \
  CallSide > /dev/null 2>&1
sed -n '/Class Both requires/,/Default method processing complete/p' \
  out/dm.txt | sed 's/^\[[^]]*\]\[[^]]*\]\[[^]]*\] //'
$CORTADO -Xtrace:vtable -cp $V2:out/standin CallSide 2>&1 | show Both:
echo "== CallSide on HotSpot with its JIT compilers"
java -XX:+UseSerialGC -cp $V2:out/hotspot CallSide 2>&1 | head -1

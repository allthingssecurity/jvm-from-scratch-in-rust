#!/bin/sh
# Chapter 10: cortado boots java.base (System.initPhase1) and prints
# through the JDK's own PrintStream. The natives and classes of the boot
# next to HotSpot's; this chapter's programs and those of chapters 4 to
# 9 on both JVMs, with the same class files; compact strings; what
# changes without a collector.
# Usage (on the VM): ./run.sh   (after ./build.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
HS="java -Xint -XX:+UseSerialGC"
./compile.sh || exit 1
echo "== Hello on cortado"
$CORTADO -Xtrace:heap -cp out/tests Hello
echo "== the boot on cortado: -Xtrace:startuptime,threads"
$CORTADO -Xtrace:startuptime,threads -cp out/tests Hello
echo "== what one println runs (-Xtrace:call)"
./calls.sh
echo "== the natives of the boot"
./natives.sh
echo "== the classes of the boot"
./classes.sh | sed -n '1,/after initPhase1, HotSpot only/p'
echo "== this chapter's programs on both"
./compare.sh
ARGS="one 'two  three'" ./compare.sh Echo
echo "== chapters 4 to 9, the same class files on both"
DIFFLINES=4 ./compare.sh Fib IntMath FloatMath Switches Calls Collatz \
  Mandel DivZero Empty Point Shapes Statics Arrays Trees Bounds NullField \
  StoreCheck Virtual Interfaces Casts InitOrder Packages NullCall \
  CastFail ShapeStore CallGone CallCount CallSecret CallThing CallPlain \
  CallTwice CallSize CallSide CallSideV CallInner Catch Finally \
  Resources Unwind Messages Npe Uncaught Overflow InitFail InitCycle \
  InitSuper InitError Uses StopsAt Circle ForgeMain PeekMain UnbornMain \
  MixupMain FalloffMain
echo "== Throwing on cortado"
$CORTADO -cp out/tests Throwing
echo "exit status $?"
echo "== String and Class in cortado's heap (-Xtrace:layout)"
$CORTADO -Xtrace:layout -cp out/tests Hello 2>&1 |
  grep -A 9 '\] java/lang/String instance'
$CORTADO -Xtrace:layout -cp out/tests Hello 2>&1 |
  grep -A 29 '\] java/lang/Class instance'
echo "== compact strings: 10,000 strings of 100 chars, -Xtrace:heap"
$CORTADO -Xtrace:heap -cp out/tests Compact latin1
$CORTADO -Xtrace:heap -cp out/tests Compact utf16
echo "== Churn (chapter 5) without a collector: HotSpot -Xmx16m, cortado"
$HS -Xmx16m -cp out/c5:out/hotspot Churn | tail -1
$CORTADO -Xtrace:heap -cp out/c5:out/hotspot Churn
echo "exit status $?"
echo "== Churn on HotSpot with Epsilon, the collector that collects nothing"
java -Xint -XX:+UnlockExperimentalVMOptions -XX:+UseEpsilonGC -Xmx64m \
  -cp out/c5:out/hotspot Churn
echo "exit status $?"
echo "== where cortado stops: String.format"
$CORTADO -cp out/tests Formatted
echo "exit status $?"
echo "== what differs: Differences on HotSpot and on cortado"
$HS -cp out/tests Differences
$CORTADO -cp out/tests Differences

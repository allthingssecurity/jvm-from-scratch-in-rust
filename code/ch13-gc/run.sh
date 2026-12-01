#!/bin/sh
# Chapter 13: a mark and sweep collector in cortado, next to HotSpot's
# Serial collector.
# Usage (on the VM): ./run.sh   (after ./build.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
./compile.sh || exit 1
echo "== Churn, chapter 5's program: 10 million objects, -Xtrace:gc"
$CORTADO -Xtrace:gc -cp out/tests Churn 2>&1 | sed -n '1,4p;$p'
echo "== the same with HotSpot's -Xlog:gc, Serial, -Xint, 16 MB"
java -Xint -XX:+UseSerialGC -Xms16m -Xmx16m -Xlog:gc:file=out/gc.log \
  -cp out/tests Churn > /dev/null
sed -n '1,3p;$p' out/gc.log
echo "== and cortado with 16 MB"
$CORTADO -Xms16m -Xmx16m -Xtrace:gc -cp out/tests Churn 2>&1 |
  grep '^\[gc\]' | sed -n '1,2p;$p'
echo "== this chapter's programs on both, 16 MB heaps"
./compare.sh
echo "== Trees: what a collection costs, -Xtrace:gc"
$CORTADO -Xms16m -Xmx16m -Xtrace:gc -cp out/tests Trees 2>&1 | grep '^\[gc\]'
echo "== the heap grows: Full, -Xms8m -Xmx64m"
./sizing.sh
echo "== collections and pauses, 16 MB"
./gcs.sh
echo "== collections and pauses, 64 MB"
SIZE=64m ./gcs.sh
echo "== earlier chapters' programs, compared"
(cd ../ch10-boot && ./compile.sh > /dev/null && ./compare.sh | tail -1 &&
  ./compare.sh Fib IntMath FloatMath Switches Calls Collatz Mandel DivZero \
  Empty Point Shapes Statics Arrays Trees Bounds NullField StoreCheck \
  Virtual Interfaces Casts InitOrder Packages NullCall CastFail ShapeStore \
  CallGone CallCount CallSecret CallThing CallPlain CallTwice CallSize \
  CallInner Catch Finally Resources Unwind Messages Npe Uncaught InitFail \
  InitCycle InitSuper InitError Uses StopsAt ForgeMain PeekMain UnbornMain \
  MixupMain FalloffMain | tail -1)
(cd ../ch11-indy && ./compile.sh > /dev/null 2>&1 && ./compare.sh | tail -1)
(cd ../ch12-jni && ./compile.sh && ./compare.sh | tail -1)
echo "== and again under -Xgc:stress"
./stress.sh
echo "== where Churn's time goes (perf)"
./profile.sh

#!/bin/sh
# Run earlier chapters' programs with -Xgc:stress,verify: a young
# collection at every GC point (every eighth one full), what was left
# behind filled with 0xff, and the heap and its cards checked around
# each collection. A root the collector does not update, or a reference
# store without its card, shows up as a different output or a panic.
# Compares with the HotSpot output those chapters' compare.sh saved.
# Usage (on the VM): ./stress.sh   (after ../ch1N-*/compare.sh)
cd "$(dirname "$0")"
CORTADO=$(pwd)/../cortado/target/release/cortado
same=0 differ=0
run() {
  dir=$1 cp=$2; shift 2
  for c in "$@"; do
    (cd ../$dir && $CORTADO -Xgc:stress,verify -Djava.library.path=out/lib \
      -cp $cp $c > out/$c.stress 2>&1)
    if cmp -s ../$dir/out/$c.hotspot ../$dir/out/$c.stress; then
      same=$((same + 1))
    else
      echo "DIFFERENT $dir $c"
      diff ../$dir/out/$c.hotspot ../$dir/out/$c.stress | head -5
      differ=$((differ + 1))
    fi
  done
}
run ch10-boot out/tests:out/hotspot Hello Strings Classes Throwing Props \
  WordCount
# Chapters 4 to 9, on the class paths chapter 10's compare.sh gives
# them (it has saved HotSpot's output for each); not chapter 5's Trees,
# whose 2.6 million objects would each start a collection.
for c in Fib IntMath FloatMath Switches Calls Collatz Mandel DivZero Empty \
  Point Shapes Statics Arrays Bounds NullField StoreCheck Virtual \
  Interfaces Casts InitOrder Packages NullCall CastFail ShapeStore \
  CallGone CallCount CallSecret CallThing CallPlain CallTwice CallSize \
  CallInner Catch Finally Resources Unwind Messages Npe Uncaught InitFail \
  InitCycle InitSuper InitError Uses StopsAt ForgeMain PeekMain UnbornMain \
  MixupMain FalloffMain; do
  case $c in
    Fib|IntMath|FloatMath|Switches|Calls|Collatz|Mandel|DivZero|Empty) p=c4 ;;
    Point|Shapes|Statics|Arrays|Bounds|NullField|StoreCheck) p=c5 ;;
    Virtual|Interfaces|Casts|InitOrder|Packages|NullCall|CastFail) p=c6 ;;
    ShapeStore) p=c6 ;;
    Call*) p=v2:out/v1 ;;
    Catch|Finally|Resources|Unwind|Messages|Npe|Uncaught) p=c7 ;;
    *Main) p=crafted ;;
    *) p=c8 ;;
  esac
  run ch10-boot out/$p:out/hotspot $c
done
run ch11-indy out/tests Concat Concats Lambda Lambdas Streams Handles \
  Records Traces Formatted
run ch12-jni out/tests Hello Streams Records Formatted Reflect Modules \
  Access Bridge
run ch14-gengc out/tests $STRESS14
echo "under -Xgc:stress,verify, the same as HotSpot: $same, different: $differ"

#!/bin/sh
# Earlier chapters' programs on cortado as this chapter leaves it,
# compared with HotSpot by those chapters' own compare.sh.
# Usage (on the VM): ./earlier.sh
cd "$(dirname "$0")"
(cd ../ch10-boot && ./compile.sh > /dev/null && ./compare.sh | tail -1 &&
  ./compare.sh Fib IntMath FloatMath Switches Calls Collatz Mandel DivZero \
  Empty Point Shapes Statics Arrays Trees Bounds NullField StoreCheck \
  Virtual Interfaces Casts InitOrder Packages NullCall CastFail ShapeStore \
  CallGone CallCount CallSecret CallThing CallPlain CallTwice CallSize \
  CallInner Catch Finally Resources Unwind Messages Npe Uncaught InitFail \
  InitCycle InitSuper InitError Uses StopsAt ForgeMain PeekMain UnbornMain \
  MixupMain FalloffMain | tail -1)
(cd ../ch11-indy && ./compile.sh > /dev/null 2>&1 && ./compare.sh | tail -1)
(cd ../ch12-jni && ./compile.sh > /dev/null && ./compare.sh | tail -1)
(cd ../ch13-gc && ./compile.sh > /dev/null && ./compare.sh | tail -1)
(cd ../ch14-gengc && ./compile.sh > /dev/null && ./compare.sh | tail -1)

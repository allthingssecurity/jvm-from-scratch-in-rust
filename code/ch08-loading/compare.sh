#!/bin/sh
# Run test programs on HotSpot's interpreter and on cortado; compare
# everything they print, standard error included (stack traces), and how
# they exit. Since this chapter cortado prints HotSpot's text about class
# loaders and modules itself, so nothing is taken out.
# Usage (on the VM): ./compare.sh [Class ...]   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO="../cortado/target/release/cortado --patch-module java.base=out/lang"
[ $# -gt 0 ] || set -- InitFail InitCycle InitSuper InitError Uses \
  Catch Finally Resources Unwind Messages Npe Uncaught Overflow
same=0 differ=0
for c in "$@"; do
  case $c in
    Calls|Collatz|Fib|FloatMath|IntMath|Switches|Mandel|Deep|DivZero)
      cp=out/c4 ;;
    Point|Shapes|Statics|Arrays|Bounds|NullField|StoreCheck) cp=out/c5 ;;
    Call*) cp=out/v2:out/v1 ;;
    NullCall|CastFail|ShapeStore) cp=out/ch06 ;;
    Init*|Uses|StopsAt) cp=out/tests ;;
    *) cp=out/c7 ;;
  esac
  java -Xint -XX:+UseSerialGC -cp $cp:out/hotspot $c > out/$c.hotspot 2>&1
  hs=$?
  $CORTADO -cp $cp:out/standin $c > out/$c.cortado 2>&1
  co=$?
  lines="$(wc -l < out/$c.cortado) lines, exit status $co"
  if cmp -s out/$c.hotspot out/$c.cortado && [ $hs = $co ]; then
    echo "same      $c: $lines"
    same=$((same + 1))
  else
    echo "DIFFERENT $c: exit status $hs (HotSpot) and $co (cortado)"
    diff out/$c.hotspot out/$c.cortado | head -20
    differ=$((differ + 1))
  fi
done
echo "same: $same, different: $differ"

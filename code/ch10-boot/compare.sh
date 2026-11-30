#!/bin/sh
# Run programs on HotSpot's interpreter and on cortado, the same class
# files on both (Out included); compare everything they print, standard
# error included, and how they exit.
# Usage (on the VM): ./compare.sh [Class ...]   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
[ $# -gt 0 ] || set -- Hello Strings Classes Throwing Echo Props WordCount
same=0 differ=0
for c in "$@"; do
  case $c in
    Fib|IntMath|FloatMath|Switches|Calls|Collatz|Mandel|DivZero|Empty) cp=out/c4 ;;
    Point|Shapes|Statics|Arrays|Trees|Bounds|NullField|StoreCheck|Churn) cp=out/c5 ;;
    Virtual|Interfaces|Casts|InitOrder|Packages|NullCall|CastFail) cp=out/c6 ;;
    ShapeStore) cp=out/c6 ;;
    Call*) cp=out/v2:out/v1 ;;
    Catch|Finally|Resources|Unwind|Messages|Npe|Uncaught|Overflow) cp=out/c7 ;;
    Init*|Uses|StopsAt) cp=out/c8 ;;
    Circle) cp=out/circle ;;
    *Main) cp=out/crafted ;;
    *) cp=out/tests ;;
  esac
  java -Xint -XX:+UseSerialGC -cp $cp:out/hotspot $c $ARGS \
    > out/$c.hotspot 2>&1
  hs=$?
  $CORTADO -cp $cp:out/hotspot $c $ARGS > out/$c.cortado 2>&1
  co=$?
  lines="$(wc -l < out/$c.cortado) lines, exit status $co"
  if cmp -s out/$c.hotspot out/$c.cortado && [ $hs = $co ]; then
    echo "same      $c: $lines"
    same=$((same + 1))
  else
    echo "DIFFERENT $c: exit status $hs (HotSpot) and $co (cortado)"
    diff out/$c.hotspot out/$c.cortado | head -${DIFFLINES:-12}
    differ=$((differ + 1))
  fi
done
echo "same: $same, different: $differ"

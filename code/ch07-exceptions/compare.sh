#!/bin/sh
# Run test programs on HotSpot's interpreter and on cortado; compare
# everything they print, standard error included (stack traces), and how
# they exit. HotSpot's text about class loaders and modules, which cortado
# does not have until chapter 8, is taken out first, and the comparison
# says so when that made the difference.
# Usage (on the VM): ./compare.sh [Class ...]   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
[ $# -gt 0 ] || set -- Catch Finally Resources Unwind Messages Npe \
  Uncaught Overflow ThrowNone ThrowNew ThrowSame ThrowDeep DeepNone
same=0 differ=0
for c in "$@"; do
  case $c in
    Call*) cp=out/v2:out/v1 ;;
    Throw*|DeepNone) cp=out/bench ;;
    NullCall|CastFail|ShapeStore) cp=out/ch06 ;;
    *) cp=out/tests ;;
  esac
  java -Xint -XX:+UseSerialGC -cp $cp:out/hotspot $c > out/$c.hotspot 2>&1
  hs=$?
  $CORTADO -cp $cp:out/standin $c > out/$c.cortado 2>&1
  co=$?
  sed -e "s/ ([^()]* of loader 'app')//g" -e "s/ (loader: 'app')//g" \
    out/$c.hotspot > out/$c.bare
  lines="$(wc -l < out/$c.cortado) lines, exit status $co"
  if cmp -s out/$c.hotspot out/$c.cortado && [ $hs = $co ]; then
    echo "same      $c: $lines"
    same=$((same + 1))
  elif cmp -s out/$c.bare out/$c.cortado && [ $hs = $co ]; then
    echo "same      $c: $lines (without HotSpot's loader text)"
    same=$((same + 1))
  else
    echo "DIFFERENT $c: exit status $hs (HotSpot) and $co (cortado)"
    diff out/$c.bare out/$c.cortado | head -20
    differ=$((differ + 1))
  fi
done
echo "same: $same, different: $differ"

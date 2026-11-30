#!/bin/sh
# Run programs on HotSpot's interpreter and on cortado, both verifying
# the class path's classes as they do by default; compare everything they
# print, standard error included, and how they exit. FLAGS (in the
# environment) go to both: FLAGS=-Xverify:none turns verification off.
# Usage (on the VM): ./compare.sh [Class ...]   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO="../cortado/target/release/cortado --patch-module java.base=out/lang"
[ $# -gt 0 ] || set -- ForgeMain PeekMain UnbornMain MixupMain FalloffMain \
  InitFail InitCycle InitSuper InitError Uses \
  Catch Finally Resources Unwind Messages Npe Uncaught
same=0 differ=0
for c in "$@"; do
  case $c in
    *Main) cp=out/crafted ;;
    Init*|Uses) cp=out/c8 ;;
    *) cp=out/c7 ;;
  esac
  java -Xint -XX:+UseSerialGC $FLAGS -cp $cp:out/hotspot $c \
    > out/$c.hotspot 2>&1
  hs=$?
  $CORTADO $FLAGS -cp $cp:out/standin $c > out/$c.cortado 2>&1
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

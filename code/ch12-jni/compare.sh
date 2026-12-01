#!/bin/sh
# Run programs on HotSpot's interpreter and on cortado, with this
# chapter's C libraries on the library path; compare everything they
# print, standard error included, and how they exit.
# Usage (on the VM): ./compare.sh [Class ...]   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
LIB=-Djava.library.path=out/lib
[ $# -gt 0 ] || set -- Hello Streams Records Formatted Reflect Modules \
  Access Bridge
same=0 differ=0
for c in "$@"; do
  java -Xint -XX:+UseSerialGC $LIB -cp out/tests $c > out/$c.hotspot 2>&1
  hs=$?
  $CORTADO $LIB -cp out/tests $c > out/$c.cortado 2>&1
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

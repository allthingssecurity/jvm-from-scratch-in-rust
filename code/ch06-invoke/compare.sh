#!/bin/sh
# Run test programs on HotSpot's interpreter and on cortado; compare what
# they print and how they exit.
# Usage (on the VM): ./compare.sh [Class ...]   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
[ $# -gt 0 ] || set -- Virtual Interfaces Casts InitOrder Packages \
  CallStatic CallVirtual CallInterface CallFifth
same=0 differ=0
for c in "$@"; do
  java -Xint -XX:+UseSerialGC -cp out/tests:out/bench:out/hotspot $c \
    > out/$c.hotspot 2>&1
  hs=$?
  $CORTADO -cp out/tests:out/bench:out/standin $c > out/$c.cortado 2>&1
  co=$?
  if cmp -s out/$c.hotspot out/$c.cortado && [ $hs = $co ]; then
    echo "same      $c: $(wc -l < out/$c.cortado) lines, exit status $co"
    same=$((same + 1))
  else
    echo "DIFFERENT $c: exit status $hs (HotSpot) and $co (cortado)"
    diff out/$c.hotspot out/$c.cortado | head -20
    differ=$((differ + 1))
  fi
done
echo "same: $same, different: $differ"

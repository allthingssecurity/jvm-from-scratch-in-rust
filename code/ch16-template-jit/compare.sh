#!/bin/sh
# This chapter's programs on HotSpot's interpreter (Serial collector)
# and on cortado with the JIT, every method compiled at its first call:
# what they print and how they exit.
# Usage (on the VM): ./compare.sh [Class ...]   (after ./compile.sh)
cd "$(dirname "$0")"
C=../cortado/target/release/cortado
[ $# -gt 0 ] || set -- Fib Loops Links Spin SuperCall Garbage Vol
same=0 differ=0
for c in "$@"; do
  java -Xint -XX:+UseSerialGC -Xmx16m -cp out $c > out/$c.hotspot 2>&1
  hs=$?
  $C -Xjit:threshold=0,sync -Xmx16m -cp out $c > out/$c.cortado 2>&1
  co=$?
  if cmp -s out/$c.hotspot out/$c.cortado && [ $hs = $co ]; then
    echo "same      $c: $(wc -l < out/$c.cortado) lines, exit status $co"
    same=$((same + 1))
  else
    echo "DIFFERENT $c: exit status $hs (HotSpot) and $co (cortado)"
    diff out/$c.hotspot out/$c.cortado | head -${DIFFLINES:-12}
    differ=$((differ + 1))
  fi
done
echo "same: $same, different: $differ"

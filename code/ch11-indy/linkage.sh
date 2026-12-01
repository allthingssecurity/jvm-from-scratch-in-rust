#!/bin/sh
# The JDK's own trace of linking (java.lang.invoke.MethodHandle.
# TRACE_METHOD_LINKAGE, printed by MethodHandleNatives in Java) on both
# JVMs, with the numbers in hidden class names taken out.
# Usage (on the VM): ./linkage.sh [Class ...]   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
T=-Djava.lang.invoke.MethodHandle.TRACE_METHOD_LINKAGE=true
[ $# -gt 0 ] || set -- Lambda Concat
for c in "$@"; do
  java -Xint -XX:+UseSerialGC $T -cp out/tests $c 2>&1 |
    sed 's|/0x[0-9a-f]*|/0x...|g' > out/$c.link.hs
  $CORTADO $T -cp out/tests $c 2>&1 |
    sed 's|/0x[0-9a-f]*|/0x...|g' > out/$c.link.co
  if cmp -s out/$c.link.hs out/$c.link.co; then
    echo "same      $c: $(wc -l < out/$c.link.co) lines of linkage trace"
  else
    echo "DIFFERENT $c"
    diff out/$c.link.hs out/$c.link.co | head -10
  fi
done
echo "== Lambda, on cortado"
cut -c1-150 out/Lambda.link.co

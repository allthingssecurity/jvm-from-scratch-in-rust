#!/bin/sh
# JNI on both JVMs: Bridge with its natives bound by name (HotSpot's
# -Xlog:jni+resolve, cortado's -Xtrace:natives), then what a native
# call and three ways of reading an array from C cost.
# Usage (on the VM): ./jni.sh   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
LIB=-Djava.library.path=out/lib
echo "== Bridge's natives, bound on first call: HotSpot, then cortado"
java -Xint -XX:+UseSerialGC $LIB -Xlog:jni+resolve=debug:file=out/jni.txt \
  -cp out/tests Bridge > /dev/null
grep 'method Bridge\.' out/jni.txt | sed 's/^\[[^]]*\]\[[^]]*\]\[[^]]*\] //'
$CORTADO -Xtrace:natives $LIB -cp out/tests Bridge 2>&1 >/dev/null |
  grep 'method Bridge\.'
echo "== JniCost on cortado (3 runs)"
for i in 1 2 3; do $CORTADO $LIB -cp out/tests JniCost; done
echo "== JniCost on java -Xint -XX:+UseSerialGC (3 runs)"
for i in 1 2 3; do
  java -Xint -XX:+UseSerialGC $LIB -cp out/tests JniCost
done

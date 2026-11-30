#!/bin/sh
# Chapter 4: cortado runs static methods of our own classes, next to
# HotSpot's interpreter.
# Usage (on the VM): ./run.sh   (after ./build.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
HS="java -Xint -XX:+UseSerialGC -cp out/tests:out/hotspot"
CO="$CORTADO -cp out/tests:out/standin"
./compile.sh || exit 1
echo "== fib(30), HotSpot -Xint and cortado"
$HS Fib
$CO Fib
echo "== the bytecode of Fib.fib (javap -c)"
javap -c -cp out/tests Fib | sed -n '/static int fib/,/^$/p'
echo "== every test program on both"
./compare.sh
echo "== IntMath and FloatMath on cortado (the same on HotSpot)"
head -12 out/IntMath.cortado | tr '\n' ' '; echo
head -19 out/FloatMath.cortado | tr '\n' ' '; echo
echo "== classes loaded for Fib"
$HS -Xlog:class+load:file=out/cl.txt Fib > /dev/null
echo "HotSpot: $(wc -l < out/cl.txt) classes"
$CO -Xtrace:class Fib 2>&1
echo "== -Xtrace:call on Calls (first lines)"
$CORTADO -Xtrace:call -cp out/tests:out/standin Calls 2>&1 | head -12
echo "== division by zero"
$HS DivZero 2>&1; echo "exit status $?"
$CO DivZero 2>&1; echo "exit status $?"
echo "== HotSpot's interpreter lets the CPU find the zero"
strace -f -e trace=none -e signal=SIGFPE $HS DivZero 2>&1 |
  grep SIGFPE | sed 's/^\[pid *[0-9]*\] //'
echo "== recursion with no end"
$HS Deep > out/deep.txt 2>&1; echo "exit status $?"
head -3 out/deep.txt
$CO Deep 2>&1; echo "exit status $?"
/usr/bin/time -o out/time.txt -f "cortado: %M KB max RSS" $CO Deep \
  > /dev/null 2>&1 || true
cat out/time.txt
echo "== how deep HotSpot gets (HowDeep counts until StackOverflowError)"
javac -d out/hsonly java/HowDeep.java
echo "-Xint: $(java -Xint -XX:+UseSerialGC -cp out/hsonly HowDeep) frames"
echo "default: $(java -XX:+UseSerialGC -cp out/hsonly HowDeep) frames"

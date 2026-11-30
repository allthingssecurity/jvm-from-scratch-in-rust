#!/bin/sh
# Chapter 7: exceptions in cortado, next to HotSpot's interpreter: the
# same output and stack traces, how javac compiles finally and
# try-with-resources, unwinding, and chapter 6's errors thrown for real.
# Usage (on the VM): ./run.sh   (after ./build.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
CJAVAP=../cortado/target/release/cjavap
HS="java -Xint -XX:+UseSerialGC"
./compile.sh || exit 1
echo "== every test program on both"
./compare.sh
echo "== chapter 6's errors and the null call, thrown now"
./compare.sh CallGone CallCount CallSecret CallThing CallPlain CallTwice \
  CallSize CallSide CallSideV CallInner NullCall CastFail ShapeStore
echo "== Resources on cortado (the end)"
tail -6 out/Resources.cortado
echo "== Uncaught on cortado"
$CORTADO -cp out/tests:out/standin Uncaught 2>&1
echo "== Npe on cortado (first cases)"
$CORTADO -cp out/tests:out/standin Npe 2>&1 | grep -v '^	at' | head -14
echo "== how javac compiles finally: Finally.f (javap -c)"
javap -c -cp out/tests Finally | sed -n '/static int f(int)/,/^$/p'
echo "== the same method's exception table (cjavap)"
$CJAVAP out/tests/Finally.class |
  sed -n '/static int f(int)/,/LineNumberTable/p' |
  sed -n '/Exception table/,/LineNumberTable/p'
echo "== try-with-resources: the first try of Resources.main (javap -c)"
javap -c -cp out/tests Resources > out/Resources.javap
sed -n '/public static void main/,/ 47: /p' out/Resources.javap
sed -n '/Exception table/,/^$/p' out/Resources.javap | head -6
echo "== Unwind.main's exception table (javap -c)"
javap -c -cp out/tests Unwind | sed -n '/Exception table/,/^}/p'
echo "== unwinding: HotSpot -Xlog:exceptions and cortado -Xtrace:exceptions"
$HS -Xlog:exceptions=info:file=out/ex.txt -cp out/tests:out/hotspot Unwind \
  > /dev/null
grep -v 'jdk\.\|java/lang/invoke\|sun\.' out/ex.txt |
  sed -e 's/^\[[^]]*\]\[[^]]*\]\[[^]]*\] //' -e 's/{0x[0-9a-f]*}//g' \
    -e 's/ (0x[0-9a-f]*)//' -e 's/thread 0x[0-9a-f]*/thread/'
$CORTADO -Xtrace:exceptions -cp out/tests:out/standin Unwind 2>&1 >/dev/null
echo "== a stack overflow: the first lines of the trace"
head -3 out/Overflow.hotspot
head -3 out/Overflow.cortado
echo "HotSpot: $(grep -c '	at' out/Overflow.hotspot) frames shown, \
cortado: $(grep -c '	at' out/Overflow.cortado)"

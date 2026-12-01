#!/bin/sh
# Chapter 11: invokedynamic and method handles in cortado, next to
# HotSpot: string concatenation, lambdas, method handles, condy; the
# classes they cost; where cortado stops (chapter 12).
# Usage (on the VM): ./run.sh   (after ./build.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
./compile.sh || exit 1
echo "== Concat and Lambda on cortado, -Xtrace:indy"
$CORTADO -Xtrace:indy -cp out/tests Concat
$CORTADO -Xtrace:indy -cp out/tests Lambda
echo "== javap -c Concat: the call site"
javap -c -cp out/tests Concat | grep -A1 invokedynamic
javap -v -cp out/tests Concat | sed -n '/^BootstrapMethods:/,$p'
echo "== the JDK's linkage trace, on both"
./linkage.sh
echo "== this chapter's programs on both"
./compare.sh
echo "== Lambdas on cortado, -Xtrace:indy"
$CORTADO -Xtrace:indy -cp out/tests Lambdas 2>&1 >/dev/null
echo "== Handles on cortado, -Xtrace:indy (the intrinsics)"
$CORTADO -Xtrace:indy -cp out/tests Handles 2>&1 >/dev/null | tail -1
echo "== Traces on cortado"
$CORTADO -cp out/tests Traces
echo "== Condy and CondyFails on cortado"
$CORTADO -cp out/condy Condy
$CORTADO -cp out/condy CondyFails
echo "== what the call sites cost in classes"
./classes.sh
echo "== the classes HotSpot's JDK spins, dumped"
./dump.sh
echo "== chapter 10's programs, still the same"
../ch10-boot/compile.sh > /dev/null && ../ch10-boot/compare.sh

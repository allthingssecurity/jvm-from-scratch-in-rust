#!/bin/sh
# Chapter 12: the module graph (initPhase2), the system class loader
# (initPhase3), reflection and JNI in cortado, next to HotSpot.
# Usage (on the VM): ./run.sh   (after ./build.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
./compile.sh || exit 1
echo "== Hello on cortado: -Xtrace:startuptime"
$CORTADO -Xtrace:startuptime -cp out/tests Hello
echo "== the modules of the boot layer"
./modules.sh
echo "== the classes of Hello"
./classes.sh
echo "== this chapter's programs on both"
./compare.sh
echo "== Reflect on cortado"
$CORTADO -cp out/tests Reflect
echo "== Modules and Access on cortado"
$CORTADO -cp out/tests Modules
$CORTADO -cp out/tests Access
echo "== Bridge on cortado"
$CORTADO -Djava.library.path=out/lib -cp out/tests Bridge
echo "== JNI"
./jni.sh
echo "== the JDK's own libzip.so"
./zip.sh
echo "== chapter 11's programs, still the same"
../ch11-indy/compile.sh > /dev/null && ../ch11-indy/compare.sh
echo "== chapter 10's programs, still the same"
../ch10-boot/compile.sh > /dev/null && ../ch10-boot/compare.sh

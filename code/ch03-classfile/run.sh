#!/bin/sh
# Chapter 3: cjavap against javap on Hello, on a zoo of class file
# features, on three broken class files, and on java.lang.
# Usage (on the VM): ./run.sh   (after ./build.sh)
set -e
cd "$(dirname "$0")"
CJAVAP=../cortado/target/release/cjavap
rm -rf out && mkdir -p out
javac -g -parameters -d out java/Zoo.java ../ch02-lab/Hello.java
echo "== cjavap Hello.class"
$CJAVAP out/Hello.class
echo "== the zoo: javap -v -p and cjavap, class by class"
ls out/*.class | wc -l
javap -v -p out/*.class > out/javap.txt
$CJAVAP out/*.class > out/cjavap.txt
python3 -I compare.py out/javap.txt out/cjavap.txt out/diffs.txt
echo "== broken class files: cjavap, javap, java"
python3 -I break.py out/Hello.class out/broken
for k in truncated badindex badutf8; do
  echo "-- $k"
  $CJAVAP out/broken/$k/Hello.class || true
  javap -v out/broken/$k/Hello.class 2>&1 | head -2 || true
  java -XX:+UseSerialGC -cp out/broken/$k Hello 2>&1 | head -2 || true
done
echo "== the same files through the boot class loader"
./boot.sh
echo "== java.lang (and its subpackages)"
./diff.sh java/lang

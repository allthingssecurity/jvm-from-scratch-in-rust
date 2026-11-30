#!/bin/sh
# Chapter 3's diff of cjavap against javap -v -p over java.base, this time
# with both reading the classes straight out of lib/modules: javap through
# the JDK's jrt file system, cjavap through cortado's jimage crate.
# Usage (on the VM): ./diff.sh   (after ./build.sh and ./load.sh, which
# writes the list of classes, out/base.txt)
set -e
cd "$(dirname "$0")"
HERE=$(pwd)
CJAVAP=$HERE/../cortado/target/release/cjavap
W=/tmp/ch08-diff
rm -rf $W && mkdir -p $W
echo "classes: $(wc -l < out/base.txt)"
echo "== javap --module java.base -v -p, 500 classes per process"
/usr/bin/time -f '%e s wall, %M KB max RSS' -o $W/time sh -c \
  "xargs -n 500 javap --module java.base -v -p < out/base.txt > $W/javap.txt"
cat $W/time
echo "== cjavap --module java.base, 500 classes per process"
/usr/bin/time -f '%e s wall, %M KB max RSS' -o $W/time sh -c \
  "xargs -n 500 $CJAVAP --module java.base < out/base.txt > $W/cjavap.txt"
cat $W/time
wc -l $W/javap.txt $W/cjavap.txt
echo "== compare, class by class"
python3 -I ../ch03-classfile/compare.py $W/javap.txt $W/cjavap.txt $W/diffs.txt

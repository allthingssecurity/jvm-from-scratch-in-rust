#!/bin/sh
# Diff cjavap against javap -v -p, class by class, over java.base or the
# part of it under PREFIX (a package path such as java/lang).
# Usage (on the VM): ./diff.sh [PREFIX]   (after ./build.sh)
set -e
cd "$(dirname "$0")"
HERE=$(pwd)
CJAVAP=$HERE/../cortado/target/release/cjavap
J=/usr/lib/jvm/java-21-openjdk-amd64
W=/tmp/ch03-diff
rm -rf $W && mkdir -p $W
# The JDK's own tool unpacks lib/modules; chapter 8 reads it in Rust.
jimage extract --include 'regex:/java\.base/.*' --dir $W/x $J/lib/modules
cd $W/x/java.base
find ${1:-.} -name '*.class' ! -name module-info.class | sed 's|^\./||' |
  sort > $W/classes.txt
echo "classes: $(wc -l < $W/classes.txt)"
echo "== javap -v -p, 500 classes per process"
/usr/bin/time -f '%e s wall, %M KB max RSS' \
  sh -c "xargs -n 500 javap -v -p < $W/classes.txt > $W/javap.txt"
echo "== cjavap, 500 classes per process"
/usr/bin/time -f '%e s wall, %M KB max RSS' \
  sh -c "xargs -n 500 $CJAVAP < $W/classes.txt > $W/cjavap.txt"
wc -l $W/javap.txt $W/cjavap.txt
echo "== compare, class by class"
python3 -I $HERE/compare.py $W/javap.txt $W/cjavap.txt $W/diffs.txt

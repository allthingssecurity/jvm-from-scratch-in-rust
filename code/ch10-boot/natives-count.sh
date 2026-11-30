#!/bin/sh
# How many native methods java.base declares: javap -p over every class
# of the module, 500 classes per process (chapter 3's batching).
# Usage (on the VM): ./natives-count.sh
cd "$(dirname "$0")"
J=/usr/lib/jvm/java-21-openjdk-amd64
mkdir -p out
../cortado/target/release/cjimage list $J/lib/modules |
  sed -n '/^Module: java.base$/,/^$/p' | grep '\.class$' |
  grep -v module-info | sed 's/^    //; s/\.class$//; s|/|.|g' > out/base.txt
echo "classes: $(wc -l < out/base.txt)"
split -l 500 out/base.txt out/batch.
for b in out/batch.*; do
  javap -p --module java.base $(cat $b)
done | grep -c ' native '
rm -f out/batch.*

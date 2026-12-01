#!/bin/sh
# The classes the JDK spins at run time, written to disk by HotSpot's
# JDK (cortado cannot write files before chapter 12): the lambda proxy of
# Lambda and the LambdaForm classes of Concat, then javap of each.
# Usage (on the VM): ./dump.sh   (after ./compile.sh)
cd "$(dirname "$0")"
D=$PWD/out/dump
rm -rf $D && mkdir -p $D && cd $D
java -Xint -Djdk.invoke.LambdaMetafactory.dumpProxyClassFiles=true \
  -cp ../tests Lambda > /dev/null
java -Xint -Djdk.invoke.MethodHandle.dumpMethodHandleInternals=true \
  -cp ../tests Concat > /dev/null
find . -name '*.class' | sort
for f in $(find . -name 'Lambda$$Lambda*.class'); do
  echo "== javap -c -p $f"
  javap -c -p "$f"
done
f=$(find . -name 'LambdaForm$MH*.class' | sort | head -1)
echo "== javap -c -p $f"
javap -c -p "$f" | head -40

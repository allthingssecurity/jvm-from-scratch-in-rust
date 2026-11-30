#!/bin/sh
# HotSpot's startup time for Hello, Concat (indy string concat) and Lambda.
# Usage (on the VM): sh hotspot-time.sh OUTDIR
set -e
O=${1:?usage: hotspot-time.sh OUTDIR}; mkdir -p "$O"
W=/tmp/probe; mkdir -p $W
javac -d $W ~/code/ch00-probe/java/Hello.java \
  ~/code/ch00-probe/java/Concat.java ~/code/ch00-probe/java/Lambda.java
cd $W
echo "--- javap -c Concat.main / Lambda.main (the call sites)"
javap -c -p Concat | grep -E 'invokedynamic|invokevirtual'
javap -c -p Lambda | grep -E 'invokedynamic|invokeinterface'
for P in Hello Concat Lambda; do
  echo "=== $P"
  hyperfine -N --warmup 3 --runs 20 --style basic \
    --export-markdown "$O/hyperfine-$P.md" \
    -n default "java -cp $W $P" \
    -n Xshare:off "java -Xshare:off -cp $W $P" \
    -n Xint "java -Xint -cp $W $P" \
    -n 'Xshare:off Xint' "java -Xshare:off -Xint -cp $W $P" 2>&1 |
    grep -E 'Benchmark|Time|Range' || true
  cat "$O/hyperfine-$P.md"
done

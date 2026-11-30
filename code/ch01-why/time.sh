#!/bin/sh
# Wall-clock time of tiny programs on HotSpot: default, without the CDS
# archive (-Xshare:off), without the JIT (-Xint), and without both.
# Usage (on the VM): sh time.sh
set -e
. ~/code/ch01-why/compile.sh
cd $W
for P in Empty Hello Concat Lambda; do
  echo "=== $P"
  hyperfine -N --warmup 3 --runs 20 --style none \
    --export-markdown $W/hf-$P.md \
    -n default "java $GC -cp $W $P" \
    -n Xshare:off "java $GC -Xshare:off -cp $W $P" \
    -n Xint "java $GC -Xint -cp $W $P" \
    -n "Xshare:off Xint" "java $GC -Xshare:off -Xint -cp $W $P"
  cat $W/hf-$P.md
done
echo "=== Hello: the collector HotSpot starts with"
hyperfine -N --warmup 3 --runs 20 --style none --export-markdown $W/hf-gc.md \
  -n UseSerialGC "java -XX:+UseSerialGC -cp $W Hello" \
  -n UseG1GC "java -XX:+UseG1GC -cp $W Hello"
cat $W/hf-gc.md

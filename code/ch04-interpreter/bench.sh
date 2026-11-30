#!/bin/sh
# Time cortado against HotSpot's interpreter and HotSpot as it comes, on
# Empty (start and exit), Fib (calls) and two loops. Measure on an
# e2-standard-2, not on the e2-micro.
# Usage (on the VM): ./bench.sh   (after ./build.sh and ./compile.sh)
set -e
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
JAVA="java -XX:+UseSerialGC -cp out/tests:out/hotspot"
for c in Empty Fib Collatz Mandel; do
  echo "=== $c"
  hyperfine -N --warmup 2 --runs 10 --style basic --export-markdown out/$c.md \
    -n cortado "$CORTADO -cp out/tests:out/standin $c" \
    -n "java -Xint" "$JAVA -Xint $c" \
    -n java "$JAVA $c" > /dev/null
  cat out/$c.md
done

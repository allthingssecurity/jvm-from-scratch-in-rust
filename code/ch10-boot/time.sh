#!/bin/sh
# Hello's whole run on both JVMs (hyperfine, 3 warm-up runs, 20
# measured), HotSpot's interpreter with and without its CDS archive;
# then the phases of the boot (5 runs each) and the memory.
# Usage (on the VM): ./time.sh   (after ./compile.sh; on e2-standard-2)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
HS="java -Xint -XX:+UseSerialGC"
hyperfine -N --warmup 3 --runs 20 --style basic \
  "$CORTADO -cp out/tests Hello" \
  "$HS -Xshare:off -cp out/tests Hello" \
  "$HS -cp out/tests Hello" 2>&1 | grep -v '^ *$'
echo "== the java.lang phase, 5 runs each"
for i in 1 2 3 4 5; do
  $CORTADO -Xtrace:startuptime -cp out/tests Hello 2>&1 >/dev/null |
    grep 'java.lang classes' | sed 's/^/cortado /'
done
for i in 1 2 3 4 5; do
  $HS -Xshare:off -Xlog:startuptime -cp out/tests Hello |
    grep -E 'java.lang classes|Create VM' | sed 's/^/HotSpot -Xshare:off /'
done
echo "== max RSS (KB)"
for c in "$CORTADO" "$HS -Xshare:off" "$HS"; do
  /usr/bin/time -f "%M $c" $c -cp out/tests Hello > /dev/null
done

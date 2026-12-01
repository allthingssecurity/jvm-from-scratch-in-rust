#!/bin/sh
# Hello's whole run, now with the module graph and the system class
# loader: cortado against HotSpot's interpreter without and with its CDS
# archive; hyperfine, 3 warm-up runs and 20 measured. Then the boot's
# phases, 5 runs each.
# Usage (on the VM): ./time.sh   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
HS="java -Xint -XX:+UseSerialGC"
hyperfine -N --warmup 3 --runs 20 --style basic \
  "$CORTADO -cp out/tests Hello" \
  "$HS -Xshare:off -cp out/tests Hello" \
  "$HS -cp out/tests Hello" 2>&1 | grep -E 'Benchmark|Time'
for i in 1 2 3 4 5; do
  $CORTADO -Xtrace:startuptime -cp out/tests Hello 2>&1 |
    grep -E 'module system|class loader'
  $HS -Xshare:off -Xlog:startuptime:file=out/st.txt -cp out/tests Hello \
    > /dev/null
  grep -E 'module system' out/st.txt | sed 's/^\[[^]]*\]\[[^]]*\]//'
done

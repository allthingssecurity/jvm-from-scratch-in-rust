#!/bin/sh
# Loading all of java.base: cortado -Xload (load, then link, every class)
# against HotSpot loading the same list with Class.forName(name, false,
# null) (LoadAll), with -Xshare:off (no CDS archive), -Xint and
# -XX:+UseSerialGC. Run on an e2-standard-2.
# Usage (on the VM): ./load.sh   (after ./build.sh)
cd "$(dirname "$0")"
R=../cortado/target/release
J=/usr/lib/jvm/java-21-openjdk-amd64
HS="java -Xshare:off -Xint -XX:+UseSerialGC"
mkdir -p out
$R/cjimage list $J/lib/modules | sed -n '/^Module: java.base$/,/^$/p' |
  grep '\.class$' | grep -v module-info |
  sed 's/^    //; s/\.class$//; s|/|.|g' > out/base.txt
echo "classes: $(wc -l < out/base.txt)"
javac -d out/load java/load/LoadAll.java
echo "== inside the process, 5 runs each"
for i in 1 2 3 4 5; do $R/cortado -Xload:out/base.txt | tail -1; done
for i in 1 2 3 4 5; do $HS -cp out/load LoadAll out/base.txt; done
echo "== the whole process"
hyperfine -N --warmup 1 --runs 10 "$R/cortado -Xload:out/base.txt" \
  "$HS -cp out/load LoadAll out/base.txt" 2>&1 | grep -v '^ *$'
echo "== memory"
/usr/bin/time -f "cortado: %M KB max RSS" -o out/time \
  $R/cortado -Xload:out/base.txt > /dev/null
cat out/time
/usr/bin/time -f "HotSpot: %M KB max RSS" -o out/time \
  $HS -cp out/load LoadAll out/base.txt > /dev/null
cat out/time
echo "== what HotSpot loaded"
$HS -Xlog:class+load:file=out/all.log -cp out/load LoadAll out/base.txt \
  > /dev/null
echo "from java.base: $(grep -c 'source: jrt:/java.base' out/all.log)," \
  "other: $(grep -vc 'source: jrt:/java.base' out/all.log)"
echo "== where cortado's time goes (perf, task-clock)"
(cd ../cortado && cargo build -q --profile profiling -p cortado)
sudo sysctl -q kernel.perf_event_paranoid=1
perf record -q -o out/perf.data ../cortado/target/profiling/cortado \
  -Xload:out/base.txt > /dev/null 2>&1
perf report -i out/perf.data --no-children --stdio 2>/dev/null |
  grep -E '^ +[0-9]' | head -12 | cut -c1-110

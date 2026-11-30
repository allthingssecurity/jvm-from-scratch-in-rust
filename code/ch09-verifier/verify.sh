#!/bin/sh
# Verifying all of java.base: cortado -Xload with -Xverify:remote (the
# default, which leaves boot classes alone) and -Xverify:all; HotSpot
# loading and linking the same list (LinkAll) without and with
# -XX:+BytecodeVerificationLocal, its flag for verifying boot classes.
# HotSpot runs with -Xshare:off -Xint -XX:+UseSerialGC. On e2-standard-2.
# Usage (on the VM): ./verify.sh   (after ./build.sh and ./compile.sh)
cd "$(dirname "$0")"
R=../cortado/target/release
J=/usr/lib/jvm/java-21-openjdk-amd64
HS="java -Xshare:off -Xint -XX:+UseSerialGC -XX:+UnlockDiagnosticVMOptions"
$R/cjimage list $J/lib/modules | sed -n '/^Module: java.base$/,/^$/p' |
  grep '\.class$' | grep -v module-info |
  sed 's/^    //; s/\.class$//; s|/|.|g' > out/base.txt
echo "classes: $(wc -l < out/base.txt)"
for v in remote all; do
  echo "== cortado -Xverify:$v, 5 runs"
  for i in 1 2 3 4 5; do $R/cortado -Xverify:$v -Xload:out/base.txt | tail -1; done
done
for v in - +; do
  echo "== HotSpot -XX:${v}BytecodeVerificationLocal, 5 runs"
  for i in 1 2 3 4 5; do
    $HS -XX:${v}BytecodeVerificationLocal -cp out/load LinkAll out/base.txt
  done
done
echo "== the whole process"
hyperfine -N --warmup 1 --runs 10 \
  "$R/cortado -Xverify:remote -Xload:out/base.txt" \
  "$R/cortado -Xverify:all -Xload:out/base.txt" \
  "$HS -XX:-BytecodeVerificationLocal -cp out/load LinkAll out/base.txt" \
  "$HS -XX:+BytecodeVerificationLocal -cp out/load LinkAll out/base.txt" \
  2>&1 | grep -E 'Benchmark|Time|Range'
echo "== how many classes HotSpot verified"
$HS -XX:+BytecodeVerificationLocal -Xlog:class+init=info:file=out/init.log \
  -cp out/load LinkAll out/base.txt > /dev/null
sed -n 's/.*End class verification for: //p' out/init.log | tr / . |
  sort -u > out/verified.txt
sort out/base.txt > out/base.sorted
echo "verified: $(wc -l < out/verified.txt)," \
  "of them in java.base: $(comm -12 out/base.sorted out/verified.txt | wc -l)"
echo "Verification failed: $(grep -c 'Verification for .* failed' out/init.log)"
echo "java.base classes HotSpot did not verify:"
comm -23 out/base.sorted out/verified.txt > out/skipped.txt
grep -v '^jdk\.internal\.reflect\.' out/skipped.txt
echo "and $(grep -c '^jdk\.internal\.reflect\.' out/skipped.txt) in jdk.internal.reflect"
echo "== where cortado's verifier spends its time (perf, task-clock)"
(cd ../cortado && cargo build -q --profile profiling -p cortado)
sudo sysctl -q kernel.perf_event_paranoid=1
perf record -q -o out/perf.data ../cortado/target/profiling/cortado \
  -Xverify:all -Xload:out/base.txt > /dev/null 2>&1
perf report -i out/perf.data --no-children --stdio 2>/dev/null |
  grep -E '^ +[0-9]' | head -12 | cut -c1-110

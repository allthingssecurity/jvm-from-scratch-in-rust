#!/bin/sh
# perf record on a Java process: frame pointers + a perf map from the JVM.
# Usage (on the VM): sh perf-java.sh
set -e
W=/tmp/probe; mkdir -p $W; cd $W
javac -d $W ~/code/ch00-probe/java/Hot.java
sudo sysctl -q kernel.perf_event_paranoid=1
sudo sysctl -q kernel.kptr_restrict=0
echo "--- jcmd Compiler.perfmap on a running JVM"
java -XX:+PreserveFramePointer -cp $W Hot 1000000000 > /dev/null &
P=$!; sleep 3
jcmd $P Compiler.perfmap
ls -l /tmp/perf-$P.map; wc -l < /tmp/perf-$P.map
grep -m3 'Hot::' /tmp/perf-$P.map || true
kill $P; wait $P || true
echo "--- perf record -g with -XX:+DumpPerfMapAtExit"
perf record -q -g -o $W/perf.data -- java -XX:+PreserveFramePointer \
  -XX:+UnlockDiagnosticVMOptions -XX:+DumpPerfMapAtExit -cp $W Hot 30000000
perf report -i $W/perf.data --stdio --no-children --sort symbol 2>/dev/null |
  grep -v '^#' | grep -v '^$' | grep '%' | head -12
echo "--- sample event"
perf evlist -i $W/perf.data
echo "--- perf stat on Hot: interpreter vs C1 vs C2 (counters if the VM has a PMU)"
for F in -Xint -XX:TieredStopAtLevel=1 -XX:-TieredCompilation; do
  echo "java $F Hot 20000"
  perf stat -e task-clock,cycles,instructions,branch-misses,L1-dcache-load-misses \
    java $F -cp $W Hot 20000 2>&1 >/dev/null |
    grep -E 'task-clock|cycles|instructions|misses|elapsed'
done

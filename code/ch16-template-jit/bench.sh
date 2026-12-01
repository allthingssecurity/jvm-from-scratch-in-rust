#!/bin/sh
# cortado's interpreter and its template JIT against HotSpot's
# interpreter and C1, every JVM with a 64 MB heap and HotSpot with the
# Serial collector: whole runs with hyperfine (one warm-up, five
# measured) of Empty (what starting costs), Fib (calls), Loops (a loop)
# and seven Are We Fast Yet benchmarks, ten iterations each. Then the
# time per iteration once warm: Rounds for fib(30) and Loops' work, and
# the median and range of the last five of Are We Fast Yet's ten.
# Measure on an e2-standard-2. Are We Fast Yet's classes are in ~/awfy
# (./awfy-setup.sh).
# Usage (on the VM): ./bench.sh [all|ours|awfy|warm]   (after ./build.sh)
cd "$(dirname "$0")"
C=$(pwd)/../cortado/target/release/cortado
J="java -XX:+UseSerialGC -Xmx64m"
AWFY="Bounce:15 List:15 Queens:15 Sieve:15 Towers:10 Richards:1 DeltaBlue:15"
WHAT=${1:-all}
# hyperfine NAME CLASSPATH ARGS...: the four JVMs on one program.
fine() {
  n=$1 cp=$2; shift 2
  hyperfine -N --warmup 1 --runs 5 --style basic \
    --export-markdown out/bench-$n.md \
    -n "cortado -Xint" "$C -Xint -Xmx64m -cp $cp $*" \
    -n "cortado -Xjit" "$C -Xjit -Xmx64m -cp $cp $*" \
    -n "java -Xint" "$J -Xint -cp $cp $*" \
    -n "java -XX:TieredStopAtLevel=1" "$J -XX:TieredStopAtLevel=1 -cp $cp $*" \
    > /dev/null
  echo "=== $n"
  cat out/bench-$n.md
}
if [ $WHAT = all ] || [ $WHAT = ours ]; then
  for c in Empty Fib Loops; do fine $c out $c; done
fi
if [ $WHAT = all ] || [ $WHAT = awfy ]; then
  for e in $AWFY; do fine ${e%:*} $HOME/awfy Harness ${e%:*} 10 ${e#*:}; done
fi
if [ $WHAT = all ] || [ $WHAT = warm ]; then
  for v in "$C -Xint" "$C -Xjit" "$J -Xint" "$J -XX:TieredStopAtLevel=1"; do
    echo "=== Rounds: $v"
    $v -Xmx64m -cp out Rounds
  done
  echo "=== Are We Fast Yet, ms per iteration once warm (iterations 6-10)"
  printf '%-10s %-18s %8s %16s\n' benchmark JVM median range
  for e in $AWFY; do
    for v in "$C -Xint" "$C -Xjit" "$J -Xint" "$J -XX:TieredStopAtLevel=1"; do
      $v -Xmx64m -cp $HOME/awfy Harness ${e%:*} 10 ${e#*:} |
        python3 -c '
import sys, statistics as st
t = [int(l.split("runtime: ")[1].strip()[:-2]) / 1e3 for l in sys.stdin
     if "runtime: " in l]
w = t[5:]
jvm = sys.argv[2].split("/")[-1].replace("-XX:+UseSerialGC -Xmx64m ", "")
print("%-10s %-18s %8.1f %7.1f-%-8.1f" % (sys.argv[1], jvm[:18],
      st.median(w), min(w), max(w)) if len(w) == 5 else sys.argv[1] + " FAILED")
' ${e%:*} "$v"
    done
  done
fi

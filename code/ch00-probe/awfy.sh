#!/bin/sh
# Are We Fast Yet (Java) under HotSpot: default (tiered, C2 at the top),
# C1 only (-XX:TieredStopAtLevel=1) and the interpreter (-Xint).
# The second argument of Harness is the suite's own (rebench.conf): a repeat
# count for some benchmarks, the problem size for others (CD, Havlak,
# Mandelbrot, NBody verify their result only for known sizes), so every mode
# runs the same value. Numbers are milliseconds per outer iteration: the
# first (cold) and the median of the last 10 (warm); 40 outer iterations
# for C2 and C1, 3 for the interpreter.
# Usage (on the VM): sh awfy.sh [BENCHMARK...]
set -e
cd ~
[ -d are-we-fast-yet ] || git clone -q https://github.com/smarr/are-we-fast-yet.git
cd are-we-fast-yet
echo "are-we-fast-yet commit $(git log -1 --format='%h %cs')"
rm -rf /tmp/awfy && mkdir -p /tmp/awfy
/usr/bin/time -f 'javac of benchmarks/Java/src: %e s' \
  javac -d /tmp/awfy benchmarks/Java/src/*.java benchmarks/Java/src/*/*.java
cd /tmp/awfy
ALL="DeltaBlue:12000 Richards:100 Json:100 CD:250 Havlak:1500 Bounce:1500
List:1500 Mandelbrot:500 NBody:250000 Permute:1000 Queens:1000 Sieve:3000
Storage:1000 Towers:600"
[ $# -gt 0 ] && ALL=$(for b in "$@"; do echo "$ALL" | tr ' ' '\n' | grep "^$b:"; done)
stats() { # reads Harness output, prints cold and warm in ms
  python3 -c '
import sys, statistics as st
t = [int(l.split("runtime: ")[1].strip()[:-2]) for l in sys.stdin
     if "runtime: " in l]
if not t: print("FAILED"); sys.exit()
warm = st.median(t[-10:])
print("%10.1f %10.1f  (%d iterations)" % (t[0] / 1e3, warm / 1e3, len(t)))
'
}
printf '%-11s %-5s %10s %10s\n' benchmark mode 'cold ms' 'warm ms'
for e in $ALL; do
  b=${e%:*}; n=${e#*:}
  printf '%-11s %-5s ' $b C2;   java -cp . Harness $b 40 $n | stats
  printf '%-11s %-5s ' $b C1;   java -XX:TieredStopAtLevel=1 -cp . Harness $b 40 $n | stats
  printf '%-11s %-5s ' $b Xint; java -Xint -cp . Harness $b 3 $n | stats
done

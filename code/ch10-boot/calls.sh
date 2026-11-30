#!/bin/sh
# What System.out.println("Hello") runs in cortado (-Xtrace:call): the
# first call, which initializes classes as it goes, and the second. A
# call made by main itself is indented two spaces; the VM's own calls
# after main (Thread.exit, Shutdown) say "from the VM".
# Usage (on the VM): ./calls.sh   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
$CORTADO -Xtrace:call -cp out/tests Twice 2>&1 >/dev/null |
  sed -n '/Twice.main/,$p' | sed 1d |
  awk '/^\[call\]   [a-z]/ { n++ } /^\[call\] [a-z].*from the VM/ { exit }
       { print > ("out/println" n ".txt") }'
for n in 1 2; do
  f=out/println$n.txt
  echo "println $n: $(wc -l < $f) calls, $(grep -c '(native)' $f) of them \
natives, $(grep -c '<clinit>' $f) initializers"
done
echo "== the second, natives only"
grep '(native)' out/println2.txt | sed 's/^\[call\] *//' | sort | uniq -c

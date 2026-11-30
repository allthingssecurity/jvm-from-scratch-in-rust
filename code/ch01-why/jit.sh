#!/bin/sh
# A first look at the JIT: which methods of Hot get compiled, at which
# tier, and what the compilers buy against the interpreter.
# Usage (on the VM): sh jit.sh
set -e
. ~/code/ch01-why/compile.sh
cd $W
echo "=== java $GC -XX:+PrintCompilation -cp . Hot 20000 "
java $GC -XX:+PrintCompilation -cp $W Hot 20000 > $W/pc.txt
cat $W/pc.txt
grep '::' $W/pc.txt | grep -v 'made not entrant' > $W/pcc.txt
echo "$(wc -l < $W/pcc.txt) compilations," \
  "$(grep -c 'made not entrant' $W/pc.txt) made not entrant; per tier:"
awk '{ t = ($3 ~ /^[0-4]$/) ? $3 : $4; print "  tier " t }' $W/pcc.txt |
  sort | uniq -c
echo "=== Hot.sum in bytecode (javap -c)"
javap -c -cp $W Hot | sed -n '/static int sum/,/^$/p'
echo "=== Hot 20000: interpreter, C1 only, C2 only, tiered (default)"
hyperfine -N --warmup 2 --runs 10 --style none --export-markdown $W/hf-hot.md \
  -n Xint "java $GC -Xint -cp $W Hot 20000" \
  -n "C1 only" "java $GC -XX:TieredStopAtLevel=1 -cp $W Hot 20000" \
  -n "C2 only" "java $GC -XX:-TieredCompilation -cp $W Hot 20000" \
  -n tiered "java $GC -cp $W Hot 20000"
cat $W/hf-hot.md

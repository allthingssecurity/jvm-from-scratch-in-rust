#!/bin/sh
# Where one Rust function spends its samples, instruction by instruction:
# profile.sh records the program, then perf annotate prints the
# function's 10 hottest instructions and how many instructions it has.
# The function is call_compiled unless SYMBOL names another.
# Usage (on the VM): ./annotate.sh CLASS [ARGS]   (after ./build.sh)
#   on the C4: EVENT=cycles ./annotate.sh Fib 30 20
set -e
cd "$(dirname "$0")"
S=${SYMBOL:-call_compiled}
./profile.sh "$@" > /dev/null
echo "== perf annotate -s $S ($*, -Xjit, ${EVENT:-task-clock}):" \
  "the 10 hottest instructions"
perf annotate -i out/perf.data -s $S --stdio 2>/dev/null |
  grep -E '^ +[0-9]+\.[0-9]+ : +[0-9a-f]+:' > out/annotate.txt
sort -rn out/annotate.txt | head -10
echo "== instructions in $S"
wc -l < out/annotate.txt

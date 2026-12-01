#!/bin/sh
# Compile this chapter's programs (with chapter 16's Fib, Loops, Rounds
# and Empty), and those of chapters 4 to 17 that difftest.sh runs.
# Usage (on the VM): ./compile.sh
set -e
cd "$(dirname "$0")"
rm -rf out && mkdir -p out
J=../ch16-template-jit/java
javac -d out java/*.java $J/Fib.java $J/Loops.java $J/Rounds.java \
  $J/Empty.java
for d in ch10-boot ch11-indy ch12-jni ch13-gc ch14-gengc ch15-threads \
  ch16-template-jit ch17-opt-jit; do
  (cd ../$d && ./compile.sh > /dev/null 2>&1) || {
    echo "$d/compile.sh failed"; exit 1; }
done

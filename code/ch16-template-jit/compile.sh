#!/bin/sh
# Compile this chapter's programs, and those of chapters 4 to 15 that
# difftest.sh runs (each chapter's own compile.sh).
# Usage (on the VM): ./compile.sh
set -e
cd "$(dirname "$0")"
rm -rf out && mkdir -p out
javac -d out java/*.java
for d in ch10-boot ch11-indy ch12-jni ch13-gc ch14-gengc ch15-threads; do
  (cd ../$d && ./compile.sh > /dev/null 2>&1) || {
    echo "$d/compile.sh failed"; exit 1; }
done

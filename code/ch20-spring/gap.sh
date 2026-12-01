#!/bin/sh
# The gap list: every native HotSpot bound for the app (all logged runs
# of baseline.sh logs, in the order of the first run that bound it),
# and whether cortado has a Rust function for it (natives::lookup).
# "registered" natives came in a registerNatives table, whether or not
# anything called them; "linked" ones were looked up because they were
# called.
# Usage (on the VM): ./gap.sh   (after ./baseline.sh logs)
set -e
cd "$(dirname "$0")"
mkdir -p out/gen out/gap
javac -d out/gen java/gen/NativeDescs.java
# Order: the exploded default run first, then what other runs add.
for r in exploded-default exploded-xint exploded-nocrc fat-default \
    fat-xint; do
  grep -E 'Dynamic-linking|Registering JNI' out/logs-$r/jni-resolve.txt |
    sed -e 's/^\[\([0-9.]*\)s\].*native method \([^] ]*\).*/\1 \2 &/' \
      -e 's/ \[[0-9.]*s\] \[Registering.*/ registered/' \
      -e 's/ \[[0-9.]*s\] \[Dynamic-linking.*/ linked/'
done | awk '!seen[$2]++' > out/gap/bound.txt
java -cp out/gen NativeDescs out/gap/bound.txt > out/gap/descs.txt
cd ../cortado
NATIVES_FILE=$PWD/../ch20-spring/out/gap/descs.txt \
  cargo test --release -q -p vm native_gap -- --ignored --nocapture 2>&1 |
  grep -E '^(have|MISSING|gap:)'

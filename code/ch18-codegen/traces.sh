#!/bin/sh
# The traces the chapter quotes, at HotSpot's thresholds (-Xjit:opt):
#   ir:     -Xtrace:ir for Checks.sum and Checks.dot, without chapter
#           18's passes (nopasses) and with them, and each optimized
#           method's "checks removed";
#   tiers:  Loops compiled by both of cortado's tiers and by HotSpot's
#           C2 (-XX:-TieredCompilation -XX:+PrintCompilation).
# Usage (on the VM): ./traces.sh ir|tiers
cd "$(dirname "$0")"
C=../cortado/target/release/cortado
ir() { # FLAGS: the IR of Checks.sum and Checks.dot
  $C $1 -Xtrace:jit,ir -cp out Checks 2>&1 |
    awk '/^\[ir\] Checks\.(sum|dot)/{p=1; print; next}
         /^\[ir\]|^\[jit\]/{p=0} p'
}
case $1 in
ir)
  echo "== -Xjit:opt,nopasses"; ir -Xjit:opt,nopasses
  echo "== -Xjit:opt"; ir -Xjit:opt
  $C -Xjit:opt -Xtrace:jit -cp out Checks 2>&1 | grep " opt Checks::" ;;
tiers)
  echo "== cortado -Xjit:opt -Xtrace:jit Loops"
  $C -Xjit:opt -Xtrace:jit -cp out Loops 2>&1 | grep -E "Loops::|^[0-9]"
  echo "== java -XX:+UseSerialGC -XX:-TieredCompilation -XX:+PrintCompilation Loops"
  java -XX:+UseSerialGC -XX:-TieredCompilation -XX:+PrintCompilation \
    -cp out Loops | grep -E "Loops::|^[0-9]+$" ;;
esac

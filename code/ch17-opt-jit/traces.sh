#!/bin/sh
# The traces the chapter quotes, at HotSpot's thresholds (-Xjit:opt):
#   ir:        -Xtrace:ir for Sum.total, with at() inlined;
#   hierarchy: -Xtrace:jit for Hierarchy (class hierarchy analysis, a
#              class that breaks it, the code thrown away);
#   retype:    -Xtrace:jit,safepoint for Retype (the same while another
#              thread runs the code);
#   deopt:     -Xtrace:jit for Deopt (every way out of optimized code);
#   osr:       Count compiled for on-stack replacement, by cortado and by
#              HotSpot's C2 (-XX:-TieredCompilation -XX:+PrintCompilation).
# Usage (on the VM): ./traces.sh ir|hierarchy|retype|deopt|osr
cd "$(dirname "$0")"
C=../cortado/target/release/cortado
case $1 in
ir)
  $C -Xjit:opt -Xtrace:jit,ir -cp out Sum 2>&1 |
    awk '/^\[ir\] Sum\.total/{p=1; print; next} /^\[ir\]|^\[jit\]/{p=0} p'
  $C -Xjit:opt -Xtrace:jit -cp out Sum 2>&1 | grep -A2 " opt Sum::total" ;;
hierarchy)
  $C -Xjit:opt -Xtrace:jit -cp out Hierarchy 2>&1 |
    grep -E "Hierarchy::step|entrant|deopt Hier|^\[jit\]   |^[0-9]|^squares" |
    grep -v "   [A-Za-z]*\.[a-z<].* @ .*not inlined\|java\.\|jdk\." ;;
retype)
  $C -Xjit:opt -Xtrace:jit,safepoint -cp out Retype 2>&1 |
    grep -E "opt Retype|Retype.*inlined|entrant|Deoptimize|deopt Retype|^worker|^main" ;;
deopt)
  $C -Xjit:opt -Xtrace:jit -cp out Deopt 2>&1 |
    grep -E "deopt Deopt|entrant: Deopt|opt Deopt::|^[^[]" ;;
osr)
  echo "== cortado -Xjit:opt -Xtrace:jit Count"
  $C -Xjit:opt -Xtrace:jit -cp out Count 2>&1 | grep -E "Count::|^[0-9]"
  echo "== java -XX:+UseSerialGC -XX:-TieredCompilation -XX:+PrintCompilation Count"
  java -XX:+UseSerialGC -XX:-TieredCompilation -XX:+PrintCompilation \
    -cp out Count | grep -E "Count::|^[0-9]+$" ;;
esac

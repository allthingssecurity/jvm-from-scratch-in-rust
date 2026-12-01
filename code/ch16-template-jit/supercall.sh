#!/bin/sh
# The bug this chapter fixes on the way: invokespecial and invokevirtual
# of one Methodref shared a resolution. SuperCall on HotSpot, on chapter
# 15's cortado (git tag ch15, copied to ~/ch15 by code/lab/push-tag.sh
# and built there), and on this chapter's, interpreted and compiled.
# Usage (on the VM): ./supercall.sh   (after ./compile.sh, and
#   cd ~/ch15/code/cortado && cargo build --release)
cd "$(dirname "$0")"
C=../cortado/target/release/cortado
for v in "java -Xint -XX:+UseSerialGC" "$HOME/ch15/code/cortado/target/release/cortado" \
  "$C -Xint" "$C -Xjit:threshold=0,sync"; do
  echo "== ${v#$HOME/}"
  $v -cp out SuperCall > out/supercall.txt 2>&1
  s=$?
  head -4 out/supercall.txt
  echo "exit status $s"
done

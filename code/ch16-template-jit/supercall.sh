#!/bin/sh
# The bug this chapter fixes on the way: invokespecial and invokevirtual
# of one Methodref shared a resolution. SuperCall on HotSpot, on chapter
# 15's cortado (git tag ch15, built in ~/ch15 as chapter 15's
# baseline.sh builds chapter 14's), and on this chapter's, interpreted
# and compiled.
# Usage (on the VM): ./supercall.sh   (after ./compile.sh)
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

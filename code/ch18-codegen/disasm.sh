#!/bin/sh
# Checks.sum's machine code: cortado's optimizing JIT (-Xjit:opt,dump
# and objdump), with chapter 17's slots (noregs) and with registers, and
# HotSpot's C2 (-XX:CompileCommand=print, through hsdis).
# Usage (on the VM): ./disasm.sh   (after ./build.sh)
cd "$(dirname "$0")"
C=$(pwd)/../cortado/target/release/cortado
mkdir -p out/dump
for m in noregs regs; do
  o=-Xjit:opt,dump; [ $m = noregs ] && o=-Xjit:opt,dump,noregs
  rm -rf out/dump/jit-dump
  (cd out/dump && $C $o -cp .. Checks > /dev/null 2>&1)
  f=$(ls out/dump/jit-dump/*opt-Checks.sum.bin | head -1)
  echo "== cortado $o: $(basename $f), $(wc -c < $f) bytes"
  objdump -b binary -m i386:x86-64 -M intel -D $f | grep -E "^ +[0-9a-f]+:" |
    sed 's/^ *//; s/\t[0-9a-f ]*\t/\t/'
done
echo "== java -XX:-TieredCompilation, C2's Checks::sum"
java -XX:+UseSerialGC -XX:-TieredCompilation -XX:+UnlockDiagnosticVMOptions \
  -XX:CompileCommand=print,Checks::sum -cp out Checks 2>/dev/null |
  sed -n '/Compiled method (c2)/,/\[Exception Handler\]/p' |
  grep -E "^  0x|;\*|^ +;" | head -80

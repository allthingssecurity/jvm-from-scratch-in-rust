#!/bin/sh
# The machine code of Fib.fib, Loops.work and Vol.set: cortado's templates
# (-Xjit:dump, disassembled by objdump) and HotSpot's C1
# (-XX:TieredStopAtLevel=1 -XX:CompileCommand=print, through hsdis).
# Usage (on the VM): ./disasm.sh   (after ./build.sh)
set -e
cd "$(dirname "$0")"
C=$(pwd)/../cortado/target/release/cortado
rm -rf out/dump && mkdir -p out/dump
for c in Fib Loops Vol; do
  (cd out/dump && $C -Xjit:dump,sync -cp .. $c > /dev/null)
done
for m in Fib.fib Loops.work Vol.set; do
  f=$(ls out/dump/jit-dump/*-$m.bin | head -1)
  echo "== cortado: $m, $(wc -c < $f) bytes"
  objdump -D -b binary -m i386:x86-64 -M intel --no-show-raw-insn $f |
    sed -n '/<.data>:/,$p' | tail -n +2
done
J="java -XX:+UseSerialGC -XX:TieredStopAtLevel=1 -XX:+UnlockDiagnosticVMOptions"
J="$J -XX:PrintAssemblyOptions=intel -XX:CompileCommand=quiet"
for m in Fib::fib Loops::work Vol::set; do
  echo "== HotSpot C1: $m"
  $J -XX:CompileCommand=print,$m -cp out ${m%::*} |
    sed -n '/^\[Verified Entry Point\]/,/^\[Exception Handler\]/p'
done

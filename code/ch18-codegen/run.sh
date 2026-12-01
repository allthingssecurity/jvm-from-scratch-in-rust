#!/bin/sh
# Chapter 18: an optimizing JIT, code quality. Everything the chapter
# shows but the long runs (bench.sh, awfy.sh, threads.sh, warstories.sh,
# the C4's counters.sh, the difftest in its other modes: longjobs.sh and
# stressjobs.sh). Run it on an e2-standard-2.
# Usage (on the VM): ./run.sh   (after ./build.sh)
cd "$(dirname "$0")"
echo "== the assembler against GNU as"
python3 ../ch16-template-jit/asm-expect.py ../cortado/jit/src/asm_tests.rs |
  tail -2
echo "== this chapter's programs on both JVMs"
./compare.sh
for t in ir tiers; do
  echo "== traces.sh $t"
  ./traces.sh $t
done
echo "== the machine code"
./disasm.sh
echo "== the threaded programs, once in each mode"
./threads.sh 1 | tail -1
echo "== every earlier program, interpreted and optimized"
./difftest.sh | tail -3

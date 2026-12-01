#!/bin/sh
# Chapter 16: a template JIT for cortado. Everything the chapter shows
# but the long runs (bench.sh, the difftest in three modes:
# longjobs.sh, and under stress: stressjobs.sh, the C4's counters.sh,
# warstories.sh). Run it on an e2-standard-2.
# Usage (on the VM): ./run.sh   (after ./build.sh)
cd "$(dirname "$0")"
echo "== the assembler against GNU as"
python3 asm-expect.py ../cortado/jit/src/asm_tests.rs | tail -4
(cd ../cortado && cargo test --release -q -p jit 2>&1 | grep "test result")
echo "== this chapter's programs on both JVMs"
./compare.sh
echo "== when each JVM compiles"
./tiers.sh
echo "== MIN_VALUE / -1"
./idiv.sh
echo "== invokespecial and invokevirtual of one Methodref"
./supercall.sh
echo "== a compiled loop and the collector"
./safepoint.sh
echo "== startup"
./startup.sh
echo "== the machine code"
./disasm.sh
echo "== every earlier program, interpreted and compiled"
./difftest.sh | tail -3

#!/bin/sh
# The store-buffering test on cortado alone, longer: 10,000 rounds of
# 1024 pairs each, for volatile fields without the fence (-Xjmm:release),
# plain fields, and volatile fields as the memory model wants them.
# Usage (on the VM): ./sb.sh [rounds]   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
N=${1:-10000}
echo "== cortado -Xjmm:release, volatile"
$CORTADO -Xjmm:release -cp out/tests Sb volatile $N
echo "== cortado, plain"
$CORTADO -cp out/tests Sb plain $N
echo "== cortado, volatile"
$CORTADO -cp out/tests Sb volatile $N

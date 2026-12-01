#!/bin/sh
# What chapter 20's changes must not break: chapter 15's thread programs
# against HotSpot and its signals; chapter 18's difftest (every program
# of chapters 4 to 18, interpreted and with every method compiled by the
# template JIT, then in chapter 18's four modes of the optimizing JIT);
# chapter 19's regression programs; and this chapter's own programs
# against HotSpot, interpreted and compiled.
# Usage (on the VM): ./earlier.sh   (after ./build-cortado.sh and
#   ./compile.sh; it compiles the earlier chapters' programs itself)
cd "$(dirname "$0")"
(cd ../ch18-codegen && ./compile.sh) || exit 1
(cd ../ch15-threads && ./compile.sh > /dev/null) || exit 1
echo "== chapter 15's programs, HotSpot and cortado"
../ch15-threads/compare.sh
echo "== chapter 15's signals"
../ch15-threads/signals.sh
echo "== chapter 18's difftest, the template JIT and the optimizing JIT"
D=../ch18-codegen/difftest.sh
JIT=-Xjit:threshold=0,sync $D
$D
JIT=-Xjit:opt,threshold=0,sync,nopasses $D
JIT=-Xjit:opt,threshold=0,sync,noregs $D
JIT=-Xjit:opt $D
echo "== chapter 19's regression programs"
../ch19-testing/regress.sh
echo "== this chapter's programs, HotSpot and cortado -Xint"
./compare.sh
echo "== the same, cortado with every method compiled"
FLAGS=-Xjit:threshold=0,sync ./compare.sh
echo "== the same, every method optimized"
FLAGS=-Xjit:opt,threshold=0,sync ./compare.sh

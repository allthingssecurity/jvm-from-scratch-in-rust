#!/bin/sh
# Run one of cfuzz's targets for SECONDS with coverage feedback, from the
# seeds chapter 19 uses, and minimize every crash it finds.
#   classfile: java.base's 7,633 classes and the generated programs'
#   jimage:    small images made by cfuzz, and lib/modules' header and
#              index (the first 64 KB of resources with them)
#   verify:    the generated programs' classes, on their own class path
#   jit:       the same, and what verifies goes through the template JIT
#              and the optimizing JIT
# The worker may use at most 2 GB of memory (ulimit -v), so that an
# allocation the size of a corrupt length field fails instead of
# swapping.
# Usage (on the VM): ./fuzz.sh TARGET SECONDS OUT SEEDS_CLASSES
cd "$(dirname "$0")"
T=$1 S=$2 OUT=$3 CLS=$4
F=../cortado/target/cov/x86_64-unknown-linux-gnu/release/cfuzz
rm -rf "$OUT" && mkdir -p "$OUT"
case $T in
  classfile) set -- --seeds jrt:java.base --seeds "$CLS" ;;
  jimage) set -- --seeds jimage:small --seeds jimage:index ;;
  verify|jit) set -- --seeds "$CLS" --cp "$CLS" ;;
esac
(ulimit -v 2000000; $F fuzz "$T" "$@" --seconds "$S" --out "$OUT" --seed 1)
for c in "$OUT"/crashes/*.bin; do
  [ -f "$c" ] || continue
  echo "== minimizing $(basename "$c")"
  (ulimit -v 2000000; $F min "$T" --cp "$CLS" "$c" "${c%.bin}.min") | tail -2
done

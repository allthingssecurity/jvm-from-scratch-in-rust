#!/bin/sh
# What a plain, a release and a volatile store, a volatile load and a
# compare-and-swap compile to on x86-64 (rustc -O, Intel syntax).
# Usage (on the VM): ./fences.sh
cd "$(dirname "$0")"
mkdir -p out
rustc -O --edition 2024 --crate-type lib --emit asm -C llvm-args=-x86-asm-syntax=intel \
  -o out/fences.s asm/fences.rs
for f in store_plain store_release store_volatile load_volatile cas; do
  echo "$f:"
  sed -n "/^$f:/,/ret$/p" out/fences.s | grep -v '^\s*\.' | grep -v "^$f:" |
    sed 's/^\s*/    /'
done

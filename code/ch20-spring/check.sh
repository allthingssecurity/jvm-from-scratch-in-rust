#!/bin/sh
# Everything this branch promises, in one run: formatting, clippy, the
# unit tests, this folder's programs on both JVMs, and chapters 12 and
# 13's programs (unchanged results).
# Usage (on the VM): ./check.sh   (after ./build.sh and ../ch12-jni,
#   ../ch13-gc pushed)
cd "$(dirname "$0")/../cortado"
cargo fmt --check && echo "cargo fmt: clean"
echo "cargo clippy: $(cargo clippy --release -q 2>&1 |
  grep -cE '^(warning|error)') warnings"
cargo build --release -q
cargo test --release -q 2>&1 | grep -E 'test result|FAILED|panicked' |
  grep -v ' 0 passed; 0 failed; 0 ignored'
echo "== this folder's programs"
(cd ../ch20-spring && ./compile.sh && ./compare.sh)
echo "== chapter 13's programs"
(cd ../ch13-gc && ./compile.sh && ./compare.sh | tail -1)
echo "== chapter 12's programs"
(cd ../ch12-jni && ./compile.sh > /dev/null 2>&1; ./compare.sh | tail -1)

#!/bin/sh
# Build cortado and chapter 19's tools twice: as usual (target/release)
# and the fuzzer with coverage feedback and overflow checks
# (target/cov/x86_64-unknown-linux-gnu/release/cfuzz). LLVM's
# SanitizerCoverage pass puts an 8-bit counter on every edge of the
# control flow graph; cfuzz's coverage.rs receives the counters. No
# fuzzing library, no nightly compiler. With --target named, RUSTFLAGS
# reach only the program, not build scripts (libc's), which have no
# counters function to link with.
# Usage (on the VM): ./build.sh
set -e
cd "$(dirname "$0")/../cortado"
cargo build --release
cargo test --release -q 2>&1 | grep -E 'test result|FAILED|panicked' |
  sort | uniq -c
RUSTFLAGS="-Cpasses=sancov-module \
  -Cllvm-args=-sanitizer-coverage-level=3 \
  -Cllvm-args=-sanitizer-coverage-inline-8bit-counters \
  -Coverflow-checks=on -Cdebug-assertions=on" \
  cargo build --release -p cfuzz --bin cfuzz --target-dir target/cov \
  --target x86_64-unknown-linux-gnu
ls -l target/release/cfuzz target/cov/x86_64-unknown-linux-gnu/release/cfuzz

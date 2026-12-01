#!/bin/sh
# Build cortado, run its unit tests, clippy and rustfmt, and compile the
# Java programs (./compile.sh).
# Usage (on the VM): ./build.sh [quick]   (quick: build and compile only)
set -e
cd "$(dirname "$0")"
(cd ../cortado && cargo build --release 2>&1 | grep -v "^ *Compiling")
if [ "$1" != quick ]; then
  (cd ../cortado && cargo test --release 2>&1 | grep -E "test result|FAIL|panicked" &&
    cargo clippy --release --all-targets -- -D warnings 2>&1 | tail -1 &&
    cargo fmt --check && echo "fmt clean")
fi
./compile.sh

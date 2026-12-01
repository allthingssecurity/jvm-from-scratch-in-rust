#!/bin/sh
# Build cortado (this branch) and run its unit tests.
# Usage (on the VM): ./build-cortado.sh
set -e
cd "$(dirname "$0")/../cortado"
cargo build --release 2>&1 | grep -E '^(warning|error)' -A6 | head -80
cargo test --release -q 2>&1 | grep -E 'test result|FAILED|panicked|error' |
  head -40

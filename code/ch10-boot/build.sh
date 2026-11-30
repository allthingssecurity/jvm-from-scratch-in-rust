#!/bin/sh
# Build cortado and run its unit tests (chapter 10).
# Usage (on the VM): ./build.sh
set -e
cd "$(dirname "$0")/../cortado"
cargo build --release
cargo test --release

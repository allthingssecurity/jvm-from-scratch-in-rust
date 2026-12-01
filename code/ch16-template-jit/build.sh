#!/bin/sh
# Build cortado (release and, for perf, profiling), run its unit tests,
# and compile the Java programs (./compile.sh).
# Usage (on the VM): ./build.sh
set -e
cd "$(dirname "$0")"
(cd ../cortado && cargo build --release && cargo test --release)
./compile.sh

#!/bin/sh
# Build cortado (the release build; profile.sh builds the profiling one
# for perf), run its unit tests, and compile the Java programs
# (./compile.sh).
# Usage (on the VM): ./build.sh
set -e
cd "$(dirname "$0")"
(cd ../cortado && cargo build --release && cargo test --release)
./compile.sh

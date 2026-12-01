#!/bin/sh
# Build cortado as chapter 14 left it (git tag ch14, copied to ~/ch14),
# the single-threaded baseline speed.sh compares with.
# Usage (on the VM): ./baseline.sh
set -e
cd ~/ch14/code/cortado
cargo build --release 2>&1 | tail -1

#!/bin/sh
# Build cortado as chapter 13 left it (git tag ch13, copied to ~/ch13),
# the mark-and-sweep baseline gcs.sh compares with.
# Usage (on the VM): ./baseline.sh
set -e
cd ~/ch13/code/cortado
cargo build --release 2>&1 | tail -1

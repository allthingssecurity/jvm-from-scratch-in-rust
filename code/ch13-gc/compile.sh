#!/bin/sh
# Compile this chapter's programs.
# Usage (on the VM): ./compile.sh
set -e
cd "$(dirname "$0")"
rm -rf out && mkdir -p out
javac -d out/tests java/tests/*.java

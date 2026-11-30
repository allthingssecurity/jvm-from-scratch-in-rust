#!/bin/sh
# Compile the test programs, and the two versions of Out (chapter 4): one
# with native println methods for cortado, one on System.out for HotSpot.
# Usage (on the VM): ./compile.sh
set -e
cd "$(dirname "$0")"
rm -rf out && mkdir -p out
javac -d out/standin java/standin/Out.java
javac -d out/hotspot java/hotspot/Out.java
javac -cp out/standin -d out/tests java/tests/*.java

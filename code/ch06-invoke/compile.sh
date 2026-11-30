#!/bin/sh
# Compile the test programs and benchmarks, the two versions of Out
# (chapter 4), and the broken programs: Call*.java are compiled against
# version 1 of the classes they use, and run against version 2.
# Usage (on the VM): ./compile.sh
set -e
cd "$(dirname "$0")"
rm -rf out && mkdir -p out
javac -d out/standin java/standin/Out.java
javac -d out/hotspot java/hotspot/Out.java
javac -cp out/standin -d out/tests java/tests/*.java java/tests/p*/*.java
javac -cp out/standin -d out/bench java/bench/*.java
# Virtual again, as javac compiled it before nestmates (JEP 181, Java 11).
javac --release 10 -implicit:none -sourcepath java/standin -d out/old \
  java/tests/Virtual.java
javac -cp out/standin -d out/v1 java/broken/v1/*.java
javac -d out/v2 java/broken/v2/*.java

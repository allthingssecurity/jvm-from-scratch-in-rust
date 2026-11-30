#!/bin/sh
# Compile chapter 7's stand-ins for java.lang's exception classes (part of
# java.base, hence --patch-module; cortado loads them from the class path
# until chapter 10), the two versions of Out (chapter 4), the test
# programs and benchmarks, and chapter 6's broken programs.
# Usage (on the VM): ./compile.sh
set -e
cd "$(dirname "$0")"
rm -rf out && mkdir -p out
javac --patch-module java.base=java/lang-standin -d out/standin \
  java/lang-standin/java/lang/*.java
javac -d out/standin java/standin/Out.java
javac -d out/hotspot java/hotspot/Out.java
javac -cp out/hotspot -d out/tests java/tests/*.java
javac -cp out/hotspot -d out/bench java/bench/*.java
C6=../ch06-invoke/java
javac -cp out/hotspot -d out/ch06 $C6/tests/*.java $C6/tests/p*/*.java
javac -cp out/hotspot -d out/v1 $C6/broken/v1/*.java
javac -d out/v2 $C6/broken/v2/*.java

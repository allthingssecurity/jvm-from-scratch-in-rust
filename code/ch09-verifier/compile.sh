#!/bin/sh
# Compile the stand-ins of chapters 7 and 8 (cortado's boot loader finds
# them through --patch-module java.base=out/lang), Out (chapter 4), the
# programs that call the crafted classes, against stubs, and then write
# the crafted classes over the stubs (craft.py); two classes that become
# final after their subclasses were compiled; the loop that links all of
# java.base; and chapter 8's tests and chapter 7's, which must still pass
# with verification on.
# Usage (on the VM): ./compile.sh
set -e
cd "$(dirname "$0")"
C7=../ch07-exceptions/java
C8=../ch08-loading/java
rm -rf out && mkdir -p out
javac --patch-module java.base=$C7/lang-standin:$C8/lang-standin \
  -d out/lang $C7/lang-standin/java/lang/*.java $C8/lang-standin/java/lang/*.java
javac -d out/standin $C7/standin/Out.java
javac -d out/hotspot $C7/hotspot/Out.java
javac -cp out/hotspot -d out/crafted java/crafted/*.java java/stubs/*.java
python3 -I craft.py out/crafted
# Base makes size() final and Sealed makes itself final in version 2,
# after Grown and Heir were compiled against version 1.
javac -cp out/hotspot -d out/final1 java/final/v1/*.java
javac -d out/final2 java/final/v2/*.java
javac -d out/load java/load/*.java
javac -cp out/hotspot -d out/c7 $C7/tests/*.java
javac -cp out/hotspot -d out/c8 $C8/tests/*.java


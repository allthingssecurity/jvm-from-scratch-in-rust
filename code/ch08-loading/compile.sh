#!/bin/sh
# Compile chapter 7's stand-ins for java.lang's exceptions with the one this
# chapter adds; cortado's boot loader finds them through --patch-module
# java.base=out/lang, in front of lib/modules, as javac found them. Then
# Out (chapter 4), the test programs, the class circle, the tests of
# chapters 4, 5 and 7, and chapter 6's broken programs.
# Usage (on the VM): ./compile.sh
set -e
cd "$(dirname "$0")"
C7=../ch07-exceptions/java
C6=../ch06-invoke/java
rm -rf out && mkdir -p out
javac --patch-module java.base=$C7/lang-standin:java/lang-standin \
  -d out/lang $C7/lang-standin/java/lang/*.java java/lang-standin/java/lang/*.java
javac -d out/standin $C7/standin/Out.java
javac -d out/hotspot $C7/hotspot/Out.java
javac -cp out/hotspot -d out/tests java/tests/*.java
javac -cp out/hotspot -d out/c4 ../ch04-interpreter/java/tests/*.java
javac -cp out/hotspot -d out/c5 ../ch05-objects/java/tests/*.java
javac -cp out/hotspot -d out/c7 $C7/tests/*.java
javac -cp out/hotspot -d out/ch06 $C6/tests/*.java $C6/tests/p*/*.java
javac -cp out/hotspot -d out/v1 $C6/broken/v1/*.java
javac -d out/v2 $C6/broken/v2/*.java
# CircleA extends CircleB extends CircleA: javac refuses the cycle, so
# CircleB is compiled with another superclass, renamed in the class file.
javac -cp out/hotspot -d out/circle java/circle/Circle.java java/circle/v1/*.java
javac -d out/circle2 java/circle/v2/*.java
python3 -I rename.py out/circle2/CircleB.class CircleZ CircleA
cp out/circle2/CircleB.class out/circle/
javac -d out/load java/load/*.java

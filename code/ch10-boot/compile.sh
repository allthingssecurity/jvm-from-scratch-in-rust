#!/bin/sh
# Compile this chapter's programs and, unchanged, those of chapters 4 to
# 9. Every program prints through Out, and since this chapter both JVMs
# run the same Out, the one on top of System.out (chapter 4's
# java/hotspot/Out.java): the stand-ins of chapters 4 to 8 are gone.
# This chapter's programs are compiled with -XDstringConcat=inline, the
# flag java.base is built with: "a" + x becomes StringBuilder calls
# instead of invokedynamic, which is chapter 11's.
# Usage (on the VM): ./compile.sh
set -e
cd "$(dirname "$0")"
C=..
rm -rf out && mkdir -p out
javac -d out/hotspot $C/ch07-exceptions/java/hotspot/Out.java
javac -XDstringConcat=inline -d out/tests java/tests/*.java
javac -cp out/hotspot -d out/c4 $C/ch04-interpreter/java/tests/*.java
javac -cp out/hotspot -d out/c5 $C/ch05-objects/java/tests/*.java
javac -cp out/hotspot -d out/c6 $C/ch06-invoke/java/tests/*.java \
  $C/ch06-invoke/java/tests/p*/*.java
javac -cp out/hotspot -d out/v1 $C/ch06-invoke/java/broken/v1/*.java
javac -d out/v2 $C/ch06-invoke/java/broken/v2/*.java
javac -cp out/hotspot -d out/c7 $C/ch07-exceptions/java/tests/*.java
javac -cp out/hotspot -d out/c8 $C/ch08-loading/java/tests/*.java
# Chapter 8's class circle and chapter 9's crafted class files.
C8=$C/ch08-loading
javac -cp out/hotspot -d out/circle $C8/java/circle/Circle.java \
  $C8/java/circle/v1/*.java
javac -d out/circle2 $C8/java/circle/v2/*.java
python3 -I $C8/rename.py out/circle2/CircleB.class CircleZ CircleA
cp out/circle2/CircleB.class out/circle/
C9=$C/ch09-verifier
javac -cp out/hotspot -d out/crafted $C9/java/crafted/*.java \
  $C9/java/stubs/*.java
python3 -I $C9/craft.py out/crafted

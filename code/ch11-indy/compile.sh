#!/bin/sh
# Compile this chapter's programs as javac compiles them by default:
# string concatenation and lambdas become invokedynamic.
# Usage (on the VM): ./compile.sh
set -e
cd "$(dirname "$0")"
rm -rf out && mkdir -p out
javac -d out/tests java/tests/*.java
# javac writes no CONSTANT_Dynamic: MakeCondy writes two classes that
# use it, with the ASM inside the JDK (an internal package, hence
# --add-exports).
X=--add-exports=java.base/jdk.internal.org.objectweb.asm=ALL-UNNAMED
javac $X -d out/make java/make/MakeCondy.java
java $X -cp out/make MakeCondy out/condy

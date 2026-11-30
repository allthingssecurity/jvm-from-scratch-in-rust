#!/bin/sh
# Chapter 2's first run: compile Hello with javac for three Java releases,
# then print each class file's header with javap -v and with cjavap.
# Usage (on the VM): ./run.sh   (after ./build.sh)
set -e
cd "$(dirname "$0")"
CJAVAP=../cortado/target/release/cjavap
echo "== toolchain"
rustc --version; cargo --version; rustfmt --version; cargo clippy --version
java -version 2>&1; javac -version 2>&1
readlink -f "$(command -v java)"
echo "== javac for Java 21, 17 and 8"
rm -rf out && mkdir -p out/21 out/17 out/8
javac -d out/21 Hello.java
javac --release 17 -d out/17 Hello.java
javac --release 8 -Xlint:-options -d out/8 Hello.java
ls -l out/*/Hello.class
echo "== where the three files differ (byte number, then octal values)"
cmp -l out/8/Hello.class out/21/Hello.class || true
cmp -l out/17/Hello.class out/21/Hello.class || true
echo "== the first 16 bytes"
od -A d -t x1 -N 16 out/21/Hello.class
echo "== javap -v (first lines)"
javap -v out/21/Hello.class | head -7
echo "== cjavap"
$CJAVAP out/21/Hello.class out/17/Hello.class out/8/Hello.class
echo "== not class files"
head -c 6 out/21/Hello.class > out/short.class
$CJAVAP out/short.class /bin/ls out/missing.class || echo "exit status $?"

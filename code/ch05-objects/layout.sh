#!/bin/sh
# Object layout: cortado's (-Xtrace:layout) and HotSpot's (JOL), with
# compressed references and class pointers (the default) and without.
# Usage (on the VM): ./layout.sh   (after ./compile.sh)
set -e
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
J=$HOME/jol/jol-cli-0.17-full.jar
if [ ! -f $J ]; then
  mkdir -p $HOME/jol
  curl -fsS -o $J \
    https://repo1.maven.org/maven2/org/openjdk/jol/jol-cli/0.17/jol-cli-0.17-full.jar
fi
echo "ea8cf31b7dc6c18810ca7aeadcbe7a2b352fb250261b8060ce513e8a99ebcd12  $J" |
  sha256sum -c
javac -cp out/tests:$J -d out/jol java/jol/JolLayouts.java
echo "== cortado -Xtrace:layout"
$CORTADO -Xtrace:layout -cp out/tests:out/standin Layouts 2>&1
CP=out/tests:out/hotspot:out/jol:$J
echo "== HotSpot (JOL), default: compressed references and class pointers"
java -XX:+UseSerialGC -cp $CP JolLayouts 2>/dev/null | grep -v '^#'
echo "== HotSpot (JOL), -XX:-UseCompressedOops -XX:-UseCompressedClassPointers"
java -XX:+UseSerialGC -XX:-UseCompressedOops -XX:-UseCompressedClassPointers \
  -cp $CP JolLayouts 2>/dev/null | grep -v '^#'

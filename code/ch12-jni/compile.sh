#!/bin/sh
# Compile this chapter's programs and its C library, libbridge.so.
# Usage (on the VM): ./compile.sh
set -e
cd "$(dirname "$0")"
JH=/usr/lib/jvm/java-21-openjdk-amd64
rm -rf out && mkdir -p out/lib
javac -d out/tests java/tests/*.java
javac --add-exports java.base/jdk.internal.misc=ALL-UNNAMED \
  -d out/tests java/access/Access.java
gcc -O2 -Wall -shared -fPIC -I$JH/include -I$JH/include/linux \
  -o out/lib/libbridge.so c/bridge.c
gcc -O2 -Wall -shared -fPIC -I$JH/include -I$JH/include/linux \
  -o out/lib/libcost.so c/cost.c

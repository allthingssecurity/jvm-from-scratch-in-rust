#!/bin/sh
# Runs inside the lab VM: builds hsdis, the disassembler plugin HotSpot's
# -XX:+PrintAssembly needs, from the JDK 21 sources with the Capstone
# backend, and installs it next to libjvm.so.
# Ubuntu's libhsdis0-fcml package does not work with JDK 21: it exports only
# the old decode_instructions entry point, and HotSpot 21 asks for
# decode_instructions_virtual, so PrintAssembly prints raw hex.
set -e
TAG=${TAG:-jdk-21.0.9-ga}
J=/usr/lib/jvm/java-21-openjdk-amd64
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_SUSPEND=1
sudo -E apt-get install -y -qq libcapstone-dev curl >/dev/null
D=$HOME/hsdis-src; mkdir -p "$D"; cd "$D"
B=https://raw.githubusercontent.com/openjdk/jdk21u/$TAG/src/utils/hsdis
curl -fsS -o hsdis.h "$B/hsdis.h"
curl -fsS -o hsdis-capstone.c "$B/capstone/hsdis-capstone.c"
# The JDK's build passes the architecture as these two macros.
gcc -O2 -shared -fPIC -I. -I/usr/include/capstone \
  -DCAPSTONE_ARCH=CS_ARCH_X86 -DCAPSTONE_MODE=CS_MODE_64 \
  -o hsdis-amd64.so hsdis-capstone.c -lcapstone
# HotSpot looks for hsdis-amd64.so next to libjvm.so, then in lib/, then
# on LD_LIBRARY_PATH.
sudo install -m 644 hsdis-amd64.so "$J/lib/server/hsdis-amd64.so"
ls -l "$J/lib/server/hsdis-amd64.so"

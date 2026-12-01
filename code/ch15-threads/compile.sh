#!/bin/sh
# Compile this chapter's programs. Hup.java uses sun.misc.Signal, for
# which javac warns that it is internal API; the warnings are dropped
# (and a failed compile runs again to show its errors).
# Usage (on the VM): ./compile.sh
set -e
cd "$(dirname "$0")"
rm -rf out && mkdir -p out
javac -d out/tests $(ls java/tests/*.java | grep -v Hup.java)
javac -d out/tests java/tests/Hup.java 2>/dev/null ||
  javac -d out/tests java/tests/Hup.java

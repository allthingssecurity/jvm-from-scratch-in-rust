#!/bin/sh
# The broken class files of run.sh, loaded by the boot class loader
# (-Xbootclasspath/a) instead of the application class loader. HotSpot
# skips its format checks for boot classes (BytecodeVerificationLocal is
# off), so not every broken file is refused.
# Usage (on the VM): ./boot.sh   (after ./run.sh)
cd "$(dirname "$0")"
for k in truncated badindex badutf8; do
  echo "-- $k, application class loader"
  java -XX:+UseSerialGC -cp out/broken/$k Hello 2>&1 | head -2
  echo "-- $k, boot class loader"
  java -XX:+UseSerialGC -Xbootclasspath/a:out/broken/$k Hello 2>&1 | head -2
done
echo "-- badindex, boot loader, with -XX:+BytecodeVerificationLocal"
java -XX:+UseSerialGC -XX:+UnlockDiagnosticVMOptions \
  -XX:+BytecodeVerificationLocal -Xbootclasspath/a:out/broken/badindex Hello 2>&1 | head -2

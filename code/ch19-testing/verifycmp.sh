#!/bin/sh
# The verifier, cortado's against HotSpot's: COUNT class files from the
# generated programs in CLASSES, each with one to three changes to its
# code (cfuzz sample), judged by cortado (a VM that has not booted, the
# class path CLASSES) and by HotSpot (VerifyAll: a fresh loader, then
# getDeclaredMethods, which links), both verifying as for any
# application class (-XX:+BytecodeVerificationRemote, the default).
# Usage (on the VM): ./verifycmp.sh CLASSES COUNT DIR
cd "$(dirname "$0")"
CLASSES=$1 COUNT=$2 DIR=$3
R=${R:-../cortado/target/release}
rm -rf "$DIR" && mkdir -p "$DIR" out/java
javac -d out/java java/VerifyAll.java || exit 1
$R/cfuzz sample --seeds "$CLASSES" --cp "$CLASSES" --count "$COUNT" \
  --out "$DIR" --seed 19 || exit 1
java -Xint -XX:+UseSerialGC -XX:+UnlockDiagnosticVMOptions \
  -XX:+BytecodeVerificationRemote \
  -cp out/java VerifyAll "$CLASSES" "$DIR" > "$DIR/hotspot.txt" 2>&1
python3 -I verdicts.py "$DIR/cortado.txt" "$DIR/hotspot.txt"

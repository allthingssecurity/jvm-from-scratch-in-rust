#!/bin/sh
# The experiment: java.util.zip.CRC32 has natives in the JDK's libzip.so
# and none in cortado's Rust. -Xjni:jdk lets cortado open the JDK's own
# libraries and bind to them through JNI.
# Usage (on the VM): ./zip.sh   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
JH=/usr/lib/jvm/java-21-openjdk-amd64
echo "== what libzip.so needs"
ldd $JH/lib/libzip.so | grep -E 'jvm|java|libz'
echo "== cortado, java.base's natives in Rust only"
$CORTADO -cp out/tests Crc 2>&1 | head -2
echo "== cortado -Xjni:jdk -Xtrace:natives"
$CORTADO -Xjni:jdk -Xtrace:natives -cp out/tests Crc 2>&1 |
  grep -v '(Rust)'
echo "== 3 runs each: cortado -Xjni:jdk; java -Xint; java -Xint without"
echo "== HotSpot's CRC32 intrinsic (-XX:-UseCRC32Intrinsics)"
for i in 1 2 3; do
  $CORTADO -Xjni:jdk -cp out/tests Crc 2>&1 | tail -1
  java -Xint -XX:+UseSerialGC -cp out/tests Crc 2>&1 | tail -1
  java -Xint -XX:+UseSerialGC -XX:+UnlockDiagnosticVMOptions \
    -XX:-UseCRC32Intrinsics -cp out/tests Crc 2>&1 | tail -1
done

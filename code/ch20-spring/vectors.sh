#!/bin/sh
# Make the zip crate's test vectors with the JDK: Deflater, Inflater,
# CRC32, Adler32 and JarOutputStream, all over the JDK's zlib.
# Usage (on the VM): ./vectors.sh   (writes ../cortado/zip/src/vectors.rs)
set -e
cd "$(dirname "$0")"
mkdir -p out/gen
javac -d out/gen java/gen/GenVectors.java
java -cp out/gen GenVectors > ../cortado/zip/src/vectors.rs
wc -l ../cortado/zip/src/vectors.rs

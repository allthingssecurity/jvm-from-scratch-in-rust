#!/bin/sh
# The class files the fuzzers start from, besides java.base: 40 programs
# from cgen, chapter 3's zoo of class file features, and the test
# programs of chapters 10 to 14 (records, lambdas, string switches,
# nest mates, annotations...), each folder compiled by javac on its own.
# Usage (on the VM): ./seeds.sh DIR
cd "$(dirname "$0")"
DIR=$1
rm -rf "$DIR" && mkdir -p "$DIR"
./gen.sh 900000 40 "$DIR/gen" > /dev/null || exit 1
mkdir -p "$DIR/cls"
cp -r "$DIR/gen/cls/." "$DIR/cls/"
javac -g -parameters -d "$DIR/cls" ../ch03-classfile/java/Zoo.java
for d in ch10-boot ch11-indy ch12-jni ch13-gc ch14-gengc; do
  javac -g -d "$DIR/cls" ../$d/java/tests/*.java 2>/dev/null ||
    echo "$d: javac refused some files"
done
echo "seed class files: $(find "$DIR/cls" -name '*.class' | wc -l)"

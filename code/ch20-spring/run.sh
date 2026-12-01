#!/bin/sh
# The chapter's demo, on an e2-standard-2: the Spring Boot app on
# HotSpot's interpreter and on cortado, interpreted and with chapter 16's
# template JIT (the exploded class path; each: start, curl, a short wrk,
# SIGTERM, the start log); the fat jar with -jar on cortado; then this
# chapter's test programs on both JVMs.
# Usage (on the VM): ./setup.sh (once), ./build.sh, ./build-cortado.sh,
#   ./compile.sh, then ./run.sh
cd "$(dirname "$0")"
export LOG=1 WRK="-t2 -c10 -d5s"
for jvm in "java -Xint -Xshare:off -Xmx256m" "cortado -Xmx256m" \
  "cortado -Xjit -Xmx256m"; do
  echo "=== $jvm"
  ./check-run.sh $jvm
done
echo "=== the fat jar: cortado -Xjit -Xmx256m -jar app/target/hello.jar"
FAT=1 LOG= WRK=none ./check-run.sh cortado -Xjit -Xmx256m
echo "=== this chapter's programs on both JVMs"
./compare.sh

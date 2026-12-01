#!/bin/sh
# How far the Spring Boot app gets on cortado: the exploded class path,
# a 512 MB heap, at most LIMIT seconds (default 600), FLAGS added.
# Prints the last lines of the app's output, the stop, the threads the
# app asked for (not run before chapter 15), the classes and natives.
# Usage (on the VM): ./try-spring.sh   (after ./build.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
X=out/exploded/BOOT-INF
mkdir -p out/try-spring
start=$(date +%s)
timeout ${LIMIT:-600} $CORTADO -Xmx512m -Xtrace:class+load,natives,threads \
  $FLAGS -cp "$X/classes:$X/lib/*" demo.HelloApp \
  > out/try-spring/stdout.txt 2> out/try-spring/stderr.txt
echo "exit status $?, after $(( $(date +%s) - start )) s"
echo "== classes loaded: $(grep -c '^\[class,load\]' out/try-spring/stderr.txt)"
echo "== natives called: $(grep -c '^\[natives\]' out/try-spring/stderr.txt)"
echo "== the app's last lines"
tail -${LINES:-15} out/try-spring/stdout.txt | cut -c1-200
echo "== threads started (recorded, not run)"
grep '^\[thread\]' out/try-spring/stderr.txt | sed 's/-[0-9][0-9]*"$/-N"/' |
  sort | uniq -c
echo "== the stop"
grep -v '^\[' out/try-spring/stderr.txt | tail -25 | cut -c1-200

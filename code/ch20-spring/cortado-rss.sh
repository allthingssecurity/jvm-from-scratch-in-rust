#!/bin/sh
# cortado's peak RSS and collections for the Spring start (to
# "Started HelloApp"), with the background preinitializer off so the run
# ends by itself, at two heap sizes, and with a 256 MB heap from the
# start (-Xms), which chapter 13's collector then rarely needs to fill.
# Usage (on the VM): ./cortado-rss.sh   (after ./build.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
X=out/exploded/BOOT-INF
for mx in 512m 256m "256m -Xms256m"; do
  echo "== -Xmx$mx"
  /usr/bin/time -f 'max RSS %M KB, %e s elapsed, %U s user' \
    $CORTADO -Xmx$mx -Xtrace:gc -Dspring.backgroundpreinitializer.ignore=true \
    -cp "$X/classes:$X/lib/*" demo.HelloApp > out/rss.txt 2> out/rss.err
  echo "exit status $?"
  grep -o 'Started HelloApp in .*' out/rss.txt
  echo "collections: $(grep -c '^\[gc\]' out/rss.err)"
  grep '^\[gc\]' out/rss.err | tail -2
  grep -v '^\[gc\]' out/rss.err | tail -3
done

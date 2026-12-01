#!/bin/sh
# What cortado's class metadata costs without running anything: the
# classes the app loads by its first answer (out/classes/cortado.log,
# from ./classes.sh cortado), loaded and linked with -Xload, no Java
# code run; maximum RSS from GNU time, and -Xtrace:metadata's count of
# what the classes hold. Hello's boot for comparison.
# Usage (on the VM): ./metadata.sh   (after ./classes.sh cortado -Xmx256m)
cd "$(dirname "$0")"
C=../cortado/target/release/cortado
X=out/exploded/BOOT-INF
grep '^\[class,load\]' out/classes/cortado.log.first |
  grep -E 'source: (jrt:/|file:)' | awk '{print $2}' > out/classes/list
echo "classes named: $(wc -l < out/classes/list)"
rss() { /usr/bin/time -f '%M' "$@" 2>&1 >/dev/null | tail -1; }
echo "Hello, max RSS: $(rss $C -cp out/tests Hello) KB"
for v in remote none; do
  echo "== -Xload, -Xverify:$v"
  /usr/bin/time -f 'max RSS %M KB' $C -Xmx256m -Xverify:$v \
    -Xtrace:metadata -cp "$X/classes:$X/lib/*" \
    -Xload:out/classes/list 2>&1 | grep -v '^cortado: '
done

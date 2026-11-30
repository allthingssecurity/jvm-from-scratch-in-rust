#!/bin/sh
# Max RSS of HotSpot running Hello (and javac), from /usr/bin/time -v.
# Usage (on the VM): sh memory.sh
W=/tmp/probe; mkdir -p $W
javac -d $W ~/code/ch00-probe/java/Hello.java
free -m
for F in "" "-Xshare:off" "-Xint" "-Xshare:off -Xint" "-XX:+UseSerialGC -Xmx64m"; do
  for i in 1 2 3; do
    /usr/bin/time -v java $F -cp $W Hello 2>&1 >/dev/null |
      awk '/Maximum resident/{print $6}'
  done | sort -n | tail -1 | xargs printf "java %-26s max RSS %s KB\n" "$F"
done
/usr/bin/time -v javac -d $W ~/code/ch00-probe/java/Hello.java 2>&1 |
  awk '/Maximum resident/{r=$6} /Elapsed/{e=$8} END{print "javac Hello.java      max RSS", r, "KB, wall", e}'
java -XX:+PrintFlagsFinal -version 2>/dev/null |
  grep -E ' (UseSerialGC|UseG1GC|MaxHeapSize|CICompilerCount) '

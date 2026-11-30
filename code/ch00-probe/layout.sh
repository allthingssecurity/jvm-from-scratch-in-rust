#!/bin/sh
# HotSpot flags, GC choice, Shenandoah, -XX:+PrintFieldLayout and JOL.
# Usage (on the VM): sh layout.sh OUTDIR
O=${1:?usage: layout.sh OUTDIR}; mkdir -p "$O"
W=/tmp/probe; mkdir -p $W
javac -d $W ~/code/ch00-probe/java/Point.java
java -XX:+PrintFlagsFinal -version > $O/flags-final.txt 2>&1
echo "PrintFlagsFinal: $(grep -c '=' $O/flags-final.txt) flags"
grep -E ' (UseSerialGC|UseParallelGC|UseG1GC|UseZGC|UseShenandoahGC|MaxHeapSize|UseCompressedOops|ObjectAlignmentInBytes|CompactFields|UseCompressedClassPointers) ' $O/flags-final.txt
echo "--- -Xlog:gc on Hello's start (which GC)"
java -Xlog:gc*:stdout -version 2>/dev/null | grep -m2 -E 'Using|Heap'
echo "--- Shenandoah, ZGC, Parallel, Serial"
for g in Shenandoah Z Parallel Serial; do
  printf '%-12s ' $g; java -XX:+Use${g}GC -Xlog:gc:stdout -cp $W Point 2>&1 | grep -m1 -E 'Using|Error|not' || echo '?'
done
echo "--- -XX:+PrintFieldLayout"
java -XX:+PrintFieldLayout -cp $W Point 2>&1 | head -3
java -XX:+UnlockDiagnosticVMOptions -XX:+PrintFieldLayout -cp $W Point > $O/fieldlayout.txt 2>&1
head -3 $O/fieldlayout.txt; grep -A14 'Layout of class Point' $O/fieldlayout.txt | head -24
echo "--- JOL"
mkdir -p ~/jol && cd ~/jol
V=$(curl -fsS https://repo1.maven.org/maven2/org/openjdk/jol/jol-cli/maven-metadata.xml | sed -n 's:.*<release>\(.*\)</release>.*:\1:p')
echo "jol-cli latest release on Maven Central: $V"
[ -f jol-cli-$V-full.jar ] || curl -fsS -O https://repo1.maven.org/maven2/org/openjdk/jol/jol-cli/$V/jol-cli-$V-full.jar
ls -l jol-cli-$V-full.jar; sha256sum jol-cli-$V-full.jar
java -jar jol-cli-$V-full.jar internals -cp $W Point 2>&1 | grep -v '^#' | head -20
java -jar jol-cli-$V-full.jar internals java.lang.String 2>&1 | grep -v '^#' | head -14
echo "--- AppArmor and RWX mappings"
sudo aa-status 2>/dev/null | head -3
cat /proc/sys/kernel/apparmor_restrict_unprivileged_userns 2>/dev/null | sed 's/^/apparmor_restrict_unprivileged_userns=/'
~/code/ch00-probe/target/release/jit-smoke | head -2

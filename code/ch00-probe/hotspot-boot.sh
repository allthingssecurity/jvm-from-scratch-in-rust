#!/bin/sh
# What HotSpot does while it boots Hello, Concat and Lambda: classes loaded
# (and which were spun at run time), native methods linked, phase times.
# Unified logging (-Xlog) writes to stdout unless told otherwise, so every
# log goes to its own file here.
# Usage (on the VM): sh hotspot-boot.sh OUTDIR
set -e
O=${1:?usage: hotspot-boot.sh OUTDIR}; mkdir -p "$O"
W=/tmp/probe; mkdir -p $W
javac -d $W ~/code/ch00-probe/java/Hello.java \
  ~/code/ch00-probe/java/Concat.java ~/code/ch00-probe/java/Lambda.java
cd $W
for P in Hello Concat Lambda; do
  echo "=== $P"
  for S in on off; do
    L=$O/classload-$P-$S.txt
    java -Xshare:$S -Xlog:class+load:file=$L -cp $W $P > /dev/null
    # Hidden classes have a /0x... suffix and no class file of their own.
    grep '/0x' $L | sed 's/.*class,load. //' > $O/hidden-$P-$S.txt || true
    printf '%s Xshare:%-3s classes %4d  from CDS archive %4d  from jrt %4d  ' \
      $P $S "$(wc -l < $L)" "$(grep -c 'shared objects file' $L || true)" \
      "$(grep -c 'source: jrt:/' $L || true)"
    printf 'hidden %2d (LambdaForm$ %2d, $$Lambda %d, Species %d)\n' \
      "$(wc -l < $O/hidden-$P-$S.txt)" \
      "$(grep -c 'LambdaForm\$' $O/hidden-$P-$S.txt || true)" \
      "$(grep -c '\$\$Lambda' $O/hidden-$P-$S.txt || true)" \
      "$(grep -c 'Species_' $L || true)"
    J=$O/jni-$P-$S.txt
    java -Xshare:$S -Xlog:jni+resolve=debug:file=$J -cp $W $P > /dev/null
    printf '%s Xshare:%-3s natives: %3d registered (RegisterNatives), ' \
      $P $S "$(grep -c 'Registering JNI native' $J || true)"
    printf '%3d linked by name (Dynamic-linking)\n' \
      "$(grep -c 'Dynamic-linking' $J || true)"
  done
  sed 's/.*\] //' $O/hidden-$P-off.txt | head -20
done
echo "=== natives linked by name during Hello's boot, Xshare:off, in order"
grep -E 'Dynamic-linking|Registering' $O/jni-Hello-off.txt |
  sed 's/.*\[\(Dynamic-linking\|Registering JNI\) native method //; s/\].*//' |
  awk '{print NR": "$0}' > $O/natives-Hello-off.txt
grep -c . $O/natives-Hello-off.txt
grep 'Dynamic-linking' $O/jni-Hello-off.txt | sed 's/.*native method //; s/ .*//' | head -60
echo "=== java.lang classes HotSpot initializes before main (first 25 loaded)"
sed 's/.*class,load. //; s/ source.*//' $O/classload-Hello-off.txt | head -25 | tr '\n' ' '; echo
echo "=== -Xlog:startuptime (Hello, Xshare:off)"
java -Xshare:off -Xlog:startuptime -cp $W Hello
echo "=== -Xlog:startuptime (Hello, default)"
java -Xlog:startuptime -cp $W Hello
echo "=== indy call sites resolved (Concat, Lambda; -Xlog:methodhandles+indy)"
for P in Hello Concat Lambda; do
  java -Xshare:off -Xlog:methodhandles+indy=debug:file=$O/indy-$P.txt \
    -cp $W $P > /dev/null
  echo "$P: $(grep -c 'resolve_invokedynamic' $O/indy-$P.txt || true) resolve_invokedynamic lines, $(wc -l < $O/indy-$P.txt) lines in all"
done
grep -m3 resolve_invokedynamic $O/indy-Concat.txt | cut -c1-160 || true
echo "=== GC and heap HotSpot picks on this machine"
java -XX:+PrintFlagsFinal -version 2>/dev/null |
  grep -E ' (UseSerialGC|UseG1GC|MaxHeapSize|InitialHeapSize|UseCompressedOops|UseCompressedClassPointers|TieredCompilation|CICompilerCount) '

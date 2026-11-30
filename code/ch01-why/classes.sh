#!/bin/sh
# Which classes HotSpot loads and initializes before and during main,
# with the CDS archive and without it (-Xlog:class+load, class+init).
# Usage (on the VM): sh classes.sh [LOGDIR]
set -e
. ~/code/ch01-why/compile.sh
O=${1:-$W/logs}; mkdir -p $O
cd $W
for P in Empty Hello Concat Lambda; do
  for S in on off; do
    L=$O/classload-$P-$S.txt; I=$O/classinit-$P-$S.txt
    java $GC -Xshare:$S -Xlog:class+load:file=$L \
      -Xlog:class+init=info:file=$I -cp $W $P > /dev/null
    # Hidden classes are spun at run time and have a /0x... suffix.
    grep '/0x' $L | sed 's/.*class,load. //' > $O/hidden-$P-$S.txt || true
    printf '%-6s Xshare:%-3s loaded %3d (CDS %3d, jrt %3d, file %d, ' \
      $P $S "$(wc -l < $L)" "$(grep -c 'shared objects file' $L || true)" \
      "$(grep -c 'source: jrt:/' $L || true)" \
      "$(grep -c 'source: file:' $L || true)"
    printf 'hidden %d), initialized %3d\n' \
      "$(wc -l < $O/hidden-$P-$S.txt)" "$(grep -c 'Initializing' $I || true)"
  done
done
echo "=== Hello, Xshare:off: the first 24 classes loaded"
sed 's/.*class,load. //; s/ source.*//' $O/classload-Hello-off.txt |
  head -24 | tr '\n' ' ' | fold -s -w 78; echo
echo "=== Hello, Xshare:off: the last 6 classes loaded"
sed 's/.*class,load. //' $O/classload-Hello-off.txt | tail -6
echo "=== Hello, Xshare:off: classes loaded per package (top 12)"
sed 's/.*class,load. //; s/ source.*//; s/\.[^.]*$//' \
  $O/classload-Hello-off.txt | sort | uniq -c | sort -rn | head -12
echo "=== Hello, Xshare:off: the first 12 classes initialized"
grep Initializing $O/classinit-Hello-off.txt | head -12 |
  sed 's/.*Initializing //; s/ (0x.*//'
echo "=== classes Hello loads that Empty does not (Xshare:off)"
for P in Empty Hello; do
  sed 's/.*class,load. //; s/ source.*//' $O/classload-$P-off.txt |
    sort > $W/$P.names
done
comm -13 $W/Empty.names $W/Hello.names
echo "=== classes Concat and Lambda load that Hello does not (Xshare:off)"
for P in Concat Lambda; do
  sed 's/.*class,load. //; s/ source.*//; s#/0x.*#/0x...#' \
    $O/classload-$P-off.txt | sort > $W/$P.names
  sed 's/.*class,load. //; s/ source.*//' $O/classload-Hello-off.txt |
    sort > $W/Hello.names
  echo "--- $P: $(comm -13 $W/Hello.names $W/$P.names | wc -l) more"
  comm -13 $W/Hello.names $W/$P.names | sed 's/\.[^.]*$//' | sort |
    uniq -c | sort -rn | head -6
  echo "    hidden: $(sed 's/ source.*//' $O/hidden-$P-off.txt | tr '\n' ' ')"
done
echo "=== invokedynamic call sites resolved (-Xlog:methodhandles+indy)"
for P in Hello Concat Lambda; do
  java $GC -Xshare:off -Xlog:methodhandles+indy=debug:file=$O/indy-$P.txt \
    -cp $W $P > /dev/null
  echo "$P: $(grep -c 'resolve_invokedynamic' $O/indy-$P.txt || true)"
done
echo "=== Hello: classes loaded only without the archive, and only with it"
for S in on off; do
  sed 's/.*class,load. //; s/ source.*//' $O/classload-Hello-$S.txt |
    sort > $W/Hello-$S.names
done
echo "--- only with -Xshare:off: $(comm -23 $W/Hello-off.names $W/Hello-on.names | wc -l)"
comm -23 $W/Hello-off.names $W/Hello-on.names | tr '\n' ' ' | fold -s -w 78
echo
echo "--- only with the archive: $(comm -13 $W/Hello-off.names $W/Hello-on.names | wc -l)"
comm -13 $W/Hello-off.names $W/Hello-on.names | tr '\n' ' ' | fold -s -w 78
echo
echo "=== Hello, Xshare:on: classes that still come from lib/modules"
grep 'source: jrt:/' $O/classload-Hello-on.txt | sed 's/.*class,load. //'
echo "=== the call sites javac wrote (javap -c)"
javap -c -p -cp $W Concat | grep invokedynamic
javap -c -p -cp $W Lambda | grep invokedynamic

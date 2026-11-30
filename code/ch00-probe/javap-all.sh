#!/bin/sh
# Time javap -v -p over every class in java.base (chapter 3 diffs cjavap
# against this). Uses the classes jimage.sh extracted to /tmp/probe-jimage/x.
# Usage (on the VM): sh javap-all.sh
set -e
X=/tmp/probe-jimage/x/java.base
cd $X
find . -name '*.class' ! -name module-info.class | sed 's|^\./||' | sort > /tmp/probe-classes.txt
echo "classes: $(wc -l < /tmp/probe-classes.txt)"
javap -v java/lang/Object.class | head -3
echo "--- one javap per class, first 50 classes"
/usr/bin/time -f '%e s wall, %M KB max RSS' sh -c \
  'head -50 /tmp/probe-classes.txt | while read c; do javap -v -p "$c" >/dev/null; done'
echo "--- batches of 500 classes per javap"
/usr/bin/time -f '%e s wall, %M KB max RSS' sh -c \
  'xargs -n 500 javap -v -p < /tmp/probe-classes.txt > /tmp/probe-javap-all.txt'
ls -l /tmp/probe-javap-all.txt; wc -l < /tmp/probe-javap-all.txt
echo "--- same, through jrt: (javap --module java.base java.lang.Object ...)"
sed 's|\.class$||; s|/|.|g' /tmp/probe-classes.txt > /tmp/probe-names.txt
/usr/bin/time -f '%e s wall, %M KB max RSS' sh -c \
  'xargs -n 500 javap --module java.base -v -p < /tmp/probe-names.txt > /tmp/probe-javap-jrt.txt'
wc -l < /tmp/probe-javap-jrt.txt

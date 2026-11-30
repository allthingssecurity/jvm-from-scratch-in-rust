#!/bin/sh
# The JDK's lib/modules: header, jimage info, compression, and our Python
# reader's copy of java/lang/Object.class against `jimage extract`.
# Usage (on the VM): sh jimage.sh
set -e
J=/usr/lib/jvm/java-21-openjdk-amd64
M=$J/lib/modules
ls -l "$(readlink -f $M)"
echo "--- first 32 bytes"
xxd -l 32 $M
echo "--- jimage info"
$J/bin/jimage info $M
echo "--- jimage list (head)"
$J/bin/jimage list $M | head -8
echo "java.base classes per jimage list: $($J/bin/jimage list $M | awk '/^Module: /{m=$2} m=="java.base" && /\.class$/' | wc -l)"
echo "--- jimage list --verbose (Object, module-info)"
$J/bin/jimage list --verbose $M | awk '/^Module: /{m=$2} m=="java.base"' |
  grep -E 'Offset|java/lang/Object.class|module-info.class' | head -5
echo "--- python reader"
R=/tmp/probe-jimage; rm -rf $R; mkdir -p $R
time python3 -I ~/code/ch00-probe/jimage_read.py $M \
  /java.base/java/lang/Object.class $R/Object-py.class
python3 -I ~/code/ch00-probe/jimage_read.py $M \
  /java.base/module-info.class $R/module-info-py.class | tail -3
echo "--- jimage extract"
cd $R && $J/bin/jimage extract --dir $R/x $M
ls $R/x | head -3; echo "... $(ls $R/x | wc -l) module folders"
find $R/x/java.base -name '*.class' | wc -l | xargs echo "java.base .class files extracted:"
cmp $R/Object-py.class $R/x/java.base/java/lang/Object.class &&
  echo "Object.class: identical ($(wc -c < $R/Object-py.class) bytes)"
cmp $R/module-info-py.class $R/x/java.base/module-info.class &&
  echo "module-info.class: identical ($(wc -c < $R/module-info-py.class) bytes)"
sha256sum $R/Object-py.class $R/x/java.base/java/lang/Object.class
javap -v $R/Object-py.class | sed -n 1,12p
echo "--- module-info of java.base (javap)"
javap $R/module-info-py.class | head -12
du -sh $R/x/java.base $R/x

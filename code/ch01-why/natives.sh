#!/bin/sh
# Native methods HotSpot binds while it boots Hello: those a class registers
# in bulk (RegisterNatives) and those looked up by name on first call.
# Usage (on the VM): sh natives.sh [LOGDIR]
set -e
. ~/code/ch01-why/compile.sh
O=${1:-$W/logs}; mkdir -p $O
cd $W
for P in Empty Hello Concat Lambda; do
  for S in on off; do
    J=$O/jni-$P-$S.txt
    java $GC -Xshare:$S -Xlog:jni+resolve=debug:file=$J -cp $W $P > /dev/null
    printf '%-6s Xshare:%-3s registered %3d, linked by name %3d\n' $P $S \
      "$(grep -c 'Registering JNI native' $J || true)" \
      "$(grep -c 'Dynamic-linking' $J || true)"
  done
done
J=$O/jni-Hello-off.txt
echo "=== Hello, Xshare:off: registered in bulk, per class"
grep 'Registering JNI' $J | sed 's/.*native method //; s/\.[^.]*\]$//' |
  uniq -c
echo "=== Hello, Xshare:off: linked by name, in the order of first call"
grep 'Dynamic-linking' $J | sed 's/.*native method //; s/ .*//' |
  awk '{ printf "%2d %s\n", NR, $0 }'

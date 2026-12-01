#!/bin/sh
# Summarize one logged HotSpot run (hs-run.sh with LOGDIR): classes by
# source, the modules classes came from, the natives bound in order
# (before and after the first request) and the threads at steady state.
# Usage (on the VM): ./summarize.sh LOGDIR
cd "$1" || exit 1
echo "== classes loaded: $(wc -l < class-load.txt)"
sed 's/.*source: //' class-load.txt |
  sed -e 's/^jrt:.*/jrt (lib\/modules)/' \
      -e 's/^jar:nested:.*/jar:nested (fat jar)/' \
      -e 's/^file:.*\.jar$/file: (a jar)/' \
      -e 's/^file:.*\/$/file: (a directory)/' \
      -e 's/^__JVM_LookupDefineClass__/__JVM_LookupDefineClass__ (hidden)/' \
      -e 's/^[a-z][A-Za-z0-9.$]*$/defined by a class (hidden or proxy)/' |
  sort | uniq -c | sort -rn
echo "== classes by module (lib/modules)"
grep -o 'source: jrt:/[a-z.0-9]*' class-load.txt | sed 's/source: jrt:\///' |
  sort | uniq -c | sort -rn
reg=$(grep -c Registering jni-resolve.txt)
dyn=$(grep -c Dynamic-linking jni-resolve.txt)
echo "== natives: registered (RegisterNatives) $reg, linked by name $dyn"
echo "== linked by name before the first request, in order"
grep Dynamic-linking jni-resolve-startup.txt |
  sed 's/^\[\([0-9.s]*\)\].*native method \([^ ]*\).*/\1 \2/'
echo "== linked by name after the first answer"
echo "   (requests, jcmd, the SIGTERM shutdown)"
grep Dynamic-linking jni-resolve.txt | sed 's/.*native method \([^ ]*\).*/\1/' |
  sort > /tmp/after.$$
grep Dynamic-linking jni-resolve-startup.txt |
  sed 's/.*native method \([^ ]*\).*/\1/' | sort > /tmp/before.$$
comm -13 /tmp/before.$$ /tmp/after.$$; rm -f /tmp/before.$$ /tmp/after.$$
echo "== registered, by class"
grep Registering jni-resolve.txt | sed 's/.*native method //; s/\]$//' |
  awk -F. '{OFS="."; NF--; print}' | uniq -c
echo "== threads at steady state (jcmd Thread.print)"
grep '^"' threads.txt | sed 's/^"\([^"]*\)".*/\1/' |
  sed 's/-[0-9][0-9]*$/-N/' | sort | uniq -c | sort -rn

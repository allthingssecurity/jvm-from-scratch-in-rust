#!/bin/sh
# The regression tests of the bugs chapter 19's tools found in cortado:
# each program in java/regress on HotSpot (-Xint) and on cortado
# interpreted, with every method compiled at its first call and at its
# second, by the template JIT and by the optimizing JIT; outputs
# compared byte for byte. Both JVMs get -Xmx64m (cortado's default) and
# 20 seconds: Pinned, the Havlak hang, took 53 s before its fix.
# Usage (on the VM): ./regress.sh
cd "$(dirname "$0")"
CO=../cortado/target/release/cortado
rm -rf out/regress && mkdir -p out/regress
javac -g -nowarn -d out/regress java/regress/*.java java/regress/pkg/*.java \
  2>/dev/null || exit 1
# MissingClass needs a class javac saw and the JVM cannot find.
rm out/regress/pkg/Gone.class
same=0 differ=0
for f in java/regress/*.java; do
  c=$(basename "$f" .java)
  o=out/regress/$c
  timeout 20 java -Xint -XX:+UseSerialGC -Xmx64m -cp out/regress "$c" \
    > "$o.hotspot" 2>&1
  for m in -Xint -Xjit:threshold=0,sync -Xjit:threshold=1,sync \
    -Xjit:opt,threshold=0,sync -Xjit:opt=1,threshold=1,sync; do
    timeout 20 $CO "$m" -cp out/regress "$c" > "$o.cortado" 2>&1 ||
      [ $? != 124 ] || echo "timeout: 20 s" >> "$o.cortado"
    if cmp -s "$o.hotspot" "$o.cortado"; then
      echo "same      $c $m"; same=$((same + 1))
    else
      echo "DIFFERENT $c $m"; diff "$o.hotspot" "$o.cortado" | head -10
      differ=$((differ + 1))
    fi
  done
done
echo "regression runs: $same the same, $differ different"

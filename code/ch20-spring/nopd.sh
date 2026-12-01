#!/bin/sh
# A war story put back: the fat jar on a copy of cortado whose
# Class.getProtectionDomain0 answers null, as it did before this
# chapter. Builds the copy in ~/variants/nopd (a few minutes).
# Usage (on the VM): ./nopd.sh
set -e
cd "$(dirname "$0")"
V=$HOME/variants/nopd
rm -rf "$V" && mkdir -p "$V" && cp -r ../cortado/. "$V"/ && rm -rf "$V/target"
python3 - "$V/vm/src/natives/lang.rs" <<'PY'
import sys
p = sys.argv[1]
s = open(p).read()
old = "|vm, t, a| Ok(reference(vm.protection_domain(t, r(a[0]))?))"
assert old in s
open(p, "w").write(s.replace(old, "|_, _, _| Ok(0)"))
PY
(cd "$V" && cargo build --release -q 2>/dev/null)
echo "== $V/target/release/cortado -Xjit -Xmx256m -jar app/target/hello.jar"
set +e
timeout 120 "$V/target/release/cortado" -Xjit -Xmx256m \
  -jar app/target/hello.jar > out/nopd.txt 2>&1
echo "exit status $?"
grep -v '^\s*$' out/nopd.txt | head -12 | cut -c1-120

#!/bin/sh
# Chapter 17's handshake and the spare stack (section 20.6): the app with
# -Xjit:opt under check-trace.sh, three times on this cortado and three
# times on a copy whose stop_the_world stops for another thread's
# collection even in Java code that Rust called (~/variants/nofix, the
# code before the fix). A collection that gives up ("not reached") is the
# fixed path being taken.
# Usage (on the VM): ./handshake.sh   (after ./build.sh)
V=~/variants/nofix/code
rm -rf ~/variants/nofix && mkdir -p $V
(cd ~/code && tar --exclude target -cf - cortado ch20-spring) | tar -xf - -C $V
python3 - $V/cortado/vm/src/safepoint.rs <<'PY'
import sys
p = sys.argv[1]; s = open(p).read()
a = "            drop(s);\n            self.blocking(t, || ());\n            return None;"
assert a in s
s = s.replace(a, "            drop(s);\n            self.block_safely(t, || ());\n            return None;")
open(p, "w").write(s)
PY
(cd $V/cortado && cargo build --release -q 2>&1 | tail -3)
for i in 1 2 3; do
  for d in ~/code/ch20-spring $V/ch20-spring; do
    echo "== $d, run $i"
    (cd $d && ./check-trace.sh -Xjit:opt -Xmx256m) |
      grep -E 'first answer|Requests|not reached|safepoints, median'
    grep -c 'Deoptimize' $d/out/check-trace/stderr.txt | sed 's/^/Deoptimize safepoints: /'
  done
done

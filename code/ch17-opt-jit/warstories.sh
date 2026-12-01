#!/bin/sh
# Two things chapter 17's optimizing JIT must get right, each taken out
# again in a copy of cortado (built in ~/variants/NAME), with the program
# that shows what goes wrong without it:
#   osrentry:    an OSR compilation whose loop no path into the method
#                reaches gets no OSR entry, and is refused; without the
#                refusal, the code starts at pc 0 (Fib, every method
#                compiled at once, -Xtrace:jit);
#   nohandshake: no safepoint after linking a class that invalidated
#                code: another thread goes on in the old code (Retype).
# Usage (on the VM): ./warstories.sh [osrentry] [nohandshake]
#   (after ./build.sh)
cd "$(dirname "$0")"
HERE=$(pwd)
# variant NAME FILE OLD NEW: a copy of cortado with OLD replaced by NEW
# in FILE (once, and it must be there), built.
variant() {
  rm -rf ~/variants/$1 && mkdir -p ~/variants
  cp -a ../cortado ~/variants/$1
  rm -rf ~/variants/$1/target/profiling ~/variants/$1/target/debug
  python3 - ~/variants/$1/$2 "$3" "$4" <<'PY'
import sys
p, old, new = sys.argv[1:]
s = open(p).read()
assert s.count(old) == 1, old
open(p, "w").write(s.replace(old, new))
PY
  (cd ~/variants/$1 && cargo build -q --release)
}
for w in ${*:-osrentry nohandshake}; do
  case $w in
  osrentry)
    echo "=== osrentry: OSR code for a loop no path reaches"
    variant osrentry jit/src/build.rs \
      "if self.o.osr_pc.is_some() && self.f.osr.is_none() {" \
      "if false && self.f.osr.is_none() {"
    for c in "$HERE/../cortado/target/release/cortado" \
      ~/variants/osrentry/target/release/cortado; do
      echo "== $c -Xjit:opt,threshold=0,sync -Xtrace:jit Fib"
      $c -Xjit:opt,threshold=0,sync -Xtrace:jit -cp out Fib \
        > out/osrentry.txt 2>&1
      s=$?
      grep -E "OSR @|at pc 0 |entrant" out/osrentry.txt |
        grep IntegerCache | sort | uniq -c | sort -rn | head -6
      grep -v "^\[jit\]" out/osrentry.txt | tail -3
      echo "exit status $s"
    done ;;
  nohandshake)
    echo "=== nohandshake: no safepoint after code is invalidated"
    variant nohandshake vm/src/opt.rs \
      "        for _ in 0..3 {
            if !self.opt.handshake.load(Acquire) {" \
      "        for _ in 0..0 {
            if !self.opt.handshake.load(Acquire) {"
    for c in "$HERE/../cortado/target/release/cortado" \
      ~/variants/nohandshake/target/release/cortado; do
      for k in 1 2 3; do
        echo "== $c -Xjit:opt Retype, run $k"
        $c -Xjit:opt -cp out Retype
        echo "exit status $?"
      done
    done ;;
  esac
done

#!/bin/sh
# Three things chapter 18's code must get right, each taken out again in
# a copy of cortado (built in ~/variants/NAME), with the program that
# shows what goes wrong without it:
#   nonnull:   a receiver's null check recorded as "non-null by
#              definition", which the null-check pass then trusts
#              everywhere, its own check included (chapter 7's Npe);
#   intervals: the values to save around a call, and so its oop map,
#              taken from the intervals instead of the exact liveness
#              (Intrinsics under -Xgc:stress,verify);
#   stride:    range checks removed for a loop counter that grows by
#              more than 1, which can wrap past Integer.MAX_VALUE
#              (Checks, every method optimized at its first call);
#   frame:     a compiled frame that calls a helper without its record
#              covering the whole frame (chapter 14's Roots, which found
#              it on the prototype, before chapter 15 gave the Reference
#              Handler its own thread).
# Usage (on the VM): ./warstories.sh [nonnull] [intervals] [stride] [frame]
#   (after ./build.sh)
cd "$(dirname "$0")"
HERE=$(pwd)
C=$HERE/../cortado/target/release/cortado
J=-Xjit:opt,threshold=0,sync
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
for w in ${*:-nonnull intervals stride frame}; do
  case $w in
  nonnull)
    echo "=== nonnull: a check that proves itself redundant"
    variant nonnull jit/src/build.rs \
      "            self.null_check(fr, args[0], st);
        }
        self.inlined += callee.code.len();" \
      "            self.null_check(fr, args[0], st);
            self.nonnull.insert(args[0]);
        }
        self.inlined += callee.code.len();"
    for c in $C ~/variants/nonnull/target/release/cortado; do
      echo "== $c $J Npe"
      (cd ../ch10-boot && $c $J -cp out/c7:out/hotspot Npe > $HERE/out/npe.txt 2>&1;
        echo "exit status $?" >> $HERE/out/npe.txt)
      (cd ../ch10-boot && $C -Xint -cp out/c7:out/hotspot Npe > $HERE/out/npe.int 2>&1;
        echo "exit status $?" >> $HERE/out/npe.int)
      diff out/npe.int out/npe.txt > out/npe.diff && echo "same as -Xint" ||
        head -12 out/npe.diff
    done ;;
  intervals)
    echo "=== intervals: oop maps from the intervals"
    variant intervals jit/src/lsra.rs \
      "                let vs: Vec<V> = after
                    .iter()
                    .filter(|&x| !matches!(at[x as usize], Where::Nowhere))
                    .collect();" \
      "                let p = num.pos[v as usize];
                let _ = after;
                let vs: Vec<V> = ivs
                    .iter()
                    .filter(|i| i.start < p && i.end > p)
                    .map(|i| i.v)
                    .collect();"
    for c in $C ~/variants/intervals/target/release/cortado; do
      echo "== $c $J -Xgc:stress,verify Intrinsics"
      $c $J -Xgc:stress,verify -cp out Intrinsics > out/intr.txt 2>&1
      s=$?
      grep -v "^\[" out/intr.txt | grep -v "^ \+[0-9]*: \|^ \+at " |
        head -6
      echo "exit status $s"
    done ;;
  stride)
    echo "=== stride: a counter that steps over Integer.MAX_VALUE"
    variant stride jit/src/passes.rs \
      "f.konst(*c).is_some_and(|c| c as u32 as i32 == 1)" \
      "f.konst(*c).is_some_and(|c| (c as u32 as i32) > 0)"
    for c in $C ~/variants/stride/target/release/cortado; do
      echo "== $c $J Checks"
      $c $J -cp out Checks
      echo "exit status $?"
    done ;;
  frame)
    echo "=== frame: a helper's record that does not cover the frame"
    variant frame vm/src/opt.rs \
      "        f.sp = f.lp + code.frame_slots;
        code" "        code"
    for c in $C ~/variants/frame/target/release/cortado; do
      echo "== $c $J -Xmx16m -Xtrace:gc Roots"
      (cd ../ch14-gengc && $c $J -Xmx16m -Xtrace:gc -cp out/tests Roots \
        > $HERE/out/roots.txt 2>&1; echo "exit status $?" >> $HERE/out/roots.txt)
      grep -v "^\[gc\] GC(" out/roots.txt | tail -4
    done ;;
  esac
done

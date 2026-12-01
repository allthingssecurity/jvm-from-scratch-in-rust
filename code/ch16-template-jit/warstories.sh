#!/bin/sh
# Four things compiled code must do for chapters 13 to 15, each taken
# out again in a copy of cortado (built in ~/variants/NAME), with the
# program that shows what goes wrong without it:
#   nogc:   compiled allocations that are not GC points (Garbage);
#   nopoll: no safepoint poll in compiled loops (Spin, -Xtrace:safepoint);
#   nocard: no card mark after a compiled putfield (Links, -Xgc:verify);
#   flip:   the first code cache, which made pages writable and not
#           executable while it copied a method in (Hello, ten runs).
# Usage (on the VM): ./warstories.sh [nogc] [nopoll] [nocard] [flip]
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
for w in ${*:-nogc nopoll nocard flip}; do
  case $w in
  nogc)
    echo "=== nogc: compiled allocations that never collect"
    variant nogc vm/src/jit.rs "if self.gc_wanted(bytes) {" \
      "if false && self.gc_wanted(bytes) {"
    for c in "$HERE/../cortado/target/release/cortado" \
      ~/variants/nogc/target/release/cortado; do
      echo "== $c -Xjit -Xmx16m -Xtrace:gc Garbage"
      $c -Xjit -Xmx16m -Xtrace:gc -cp out Garbage > out/garbage.txt 2>&1
      s=$?
      grep -v "^\[gc\] GC(" out/garbage.txt | tail -4
      echo "exit status $s"
    done ;;
  nopoll)
    echo "=== nopoll: compiled loops without a safepoint poll"
    variant nopoll jit/src/compile.rs \
      "if returns || flow::targets(i).iter().any(|&t| t <= i.pc) {" \
      "if returns {"
    ./safepoint.sh ~/variants/nopoll/target/release/cortado ;;
  nocard)
    echo "=== nocard: a compiled putfield without its card mark"
    variant nocard jit/src/compile.rs "self.card_mark();" "let _ = 0;"
    for c in "$HERE/../cortado/target/release/cortado" \
      ~/variants/nocard/target/release/cortado; do
      echo "== $c -Xjit -Xgc:verify Links"
      $c -Xjit -Xgc:verify -Xmx16m -cp out Links > out/links.txt 2>&1
      s=$?
      tail -3 out/links.txt
      echo "exit status $s"
    done ;;
  flip)
    echo "=== flip: mprotect each method's pages while copying it in"
    variant flip jit/src/cache.rs \
      "            let to = self.write.add(start);
            std::ptr::copy_nonoverlapping(code.as_ptr(), to, code.len());" \
      "            let first = start / 4096 * 4096;
            let n = end.next_multiple_of(4096) - first;
            let p = self.exec.add(first).cast();
            let rw = libc::PROT_READ | libc::PROT_WRITE;
            let rx = libc::PROT_READ | libc::PROT_EXEC;
            assert_eq!(libc::mprotect(p, n, rw), 0);
            let to = self.exec.add(start);
            std::ptr::copy_nonoverlapping(code.as_ptr(), to, code.len());
            assert_eq!(libc::mprotect(p, n, rx), 0);"
    cd ../ch10-boot
    for c in "$HERE/../cortado/target/release/cortado" \
      ~/variants/flip/target/release/cortado; do
      echo "== $c -Xjit:threshold=0 Hello, ten runs: exit statuses"
      for i in 1 2 3 4 5 6 7 8 9 10; do
        $c -Xjit:threshold=0 -cp out/tests Hello > /dev/null 2>&1
        printf '%s ' $?
      done
      echo
    done
    cd "$HERE" ;;
  esac
done

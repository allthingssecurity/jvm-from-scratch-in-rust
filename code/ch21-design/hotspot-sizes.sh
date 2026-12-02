#!/bin/sh
# Lines of source in HotSpot and java.base for the parts chapter 21 says
# cortado leaves out. Physical lines (wc -l), comments and the license
# header included, of a checkout of openjdk/jdk at tag jdk-21+35.
# Read-only: it runs find, cat, wc and git ls-tree, nothing else.
# Usage: ./hotspot-sizes.sh [CHECKOUT]   (default ~/jdk21)
# A checkout like the lab's (blob-less, sparse; about 25 MB of objects):
#   git clone --filter=blob:none --no-checkout \
#     https://github.com/openjdk/jdk ~/jdk21 && cd ~/jdk21
#   git sparse-checkout set src/hotspot/share src/hotspot/os/linux \
#     src/hotspot/os/posix src/java.base && git checkout jdk-21+35
# On the lab, from the Mac (the checkout is on jvm2, and is sparse: it has
# src/hotspot/share, src/hotspot/os/{linux,posix} and src/java.base):
#   code/lab/record.sh jvm2 results/raw/ch21-hotspot-sizes-std2.txt \
#     'bash -s' < code/ch21-design/hotspot-sizes.sh
J=${1:-$HOME/jdk21}
cd "$J" || exit 1
TAGS=$(git tag --points-at HEAD | tr "\n" " ")
echo "checkout: $TAGS$(git rev-parse --short HEAD)"
S=src/hotspot/share
B=src/java.base/share/classes

# lines NAME FILES...: the lines of the files, and how many files.
lines() {
  name=$1; shift
  n=0; t=0
  for f in "$@"; do
    [ -f "$f" ] || continue
    n=$((n + 1)); t=$((t + $(wc -l < "$f")))
  done
  printf '%9s lines %5s files  %s\n' "$t" "$n" "$name"
}
# tree NAME DIR...: every C++ and Java source under the directories.
tree() {
  name=$1; shift
  # shellcheck disable=SC2046
  lines "$name" $(find "$@" -type f \( -name '*.cpp' -o -name '*.hpp' \
    -o -name '*.c' -o -name '*.h' -o -name '*.java' -o -name '*.ad' \) |
    sort)
}

echo "== HotSpot, src/hotspot/share"
tree "all of share" $S
tree "interpreter" $S/interpreter
tree "c1 (C1)" $S/c1
tree "opto (C2)" $S/opto
lines "C2 escape analysis: opto/escape.*" $S/opto/escape.*
lines "C2 loop optimizations: opto/loop*, superword.*" $S/opto/loop* \
  $S/opto/superword.*
lines "C2 bytecode parser: opto/parse*" $S/opto/parse*
lines "profiles: oops/methodData.*, ci/ciMethodData.*" \
  $S/oops/methodData.* $S/ci/ciMethodData.*
tree "ci (compiler interface)" $S/ci
tree "code (code cache, nmethods, deopt info)" $S/code
tree "compiler (policy, oop maps)" $S/compiler
tree "jvmci" $S/jvmci
for g in serial parallel g1 shenandoah z x epsilon shared; do
  tree "gc/$g" $S/gc/$g
done
tree "cds" $S/cds
tree "jfr" $S/jfr
lines "jvmti: prims/jvmti*.cpp, .hpp" $S/prims/jvmti*.cpp $S/prims/jvmti*.hpp
tree "prims (JNI, JVM_ entry points, jvmti, Unsafe)" $S/prims
lines "Loom in the VM: runtime/continuation*, stackChunk*" \
  $S/runtime/continuation* $S/runtime/stackChunkFrameStream* \
  $S/oops/stackChunkOop* $S/oops/instanceStackChunkKlass*
lines "class file parser and verifier" $S/classfile/classFileParser.* \
  $S/classfile/verifier.* $S/classfile/stackMapTable.* \
  $S/classfile/stackMapFrame.*
tree "runtime" $S/runtime
tree "os/linux" src/hotspot/os/linux
tree "os/posix" src/hotspot/os/posix

echo "== java.base, Java"
lines "Loom in Java: VirtualThread, Continuation, ThreadBuilders" \
  $B/java/lang/VirtualThread.java $B/jdk/internal/vm/Continuation.java \
  $B/java/lang/ThreadBuilders.java
lines "ForkJoinPool (the virtual thread scheduler)" \
  $B/java/util/concurrent/ForkJoinPool.java

echo "== files per port (git ls-tree: names only, the sparse checkout"
echo "   has no contents for these)"
for d in src/hotspot/cpu/x86 src/hotspot/cpu/aarch64 \
  src/hotspot/os_cpu/linux_x86 src/hotspot/os_cpu/linux_aarch64 \
  src/hotspot/os_cpu/bsd_aarch64 src/hotspot/os/bsd; do
  printf '%5s files  %s\n' \
    "$(git ls-tree -r --name-only HEAD "$d" | wc -l)" "$d"
done

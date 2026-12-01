#!/bin/sh
# Run one generated program on HotSpot (-Xint, Serial, -Xmx64m: the
# heap cortado gets by default) and on cortado in every mode of MODES,
# and, when STRESS is set, in every mode of STRESS_MODES too. Each
# output gets the exit status as its last line and is compared with
# HotSpot's byte for byte.
# Prints the program's verdict: "P12 int=same jit0=DIFF ..." and
# TIMEOUT if a run took more than 120 s.
# Usage (on the VM): ./one.sh DIR CLASS
cd "$(dirname "$0")"
DIR=$1 C=$2
CO=../cortado/target/release/cortado
# OPT_MODES: the optimizing JIT's modes (chapters 17 and 18).
OPT_MODES=${OPT_MODES:-"opt0 opt1 opt"}
MODES=${MODES:-"int jit0 jit1 jit $OPT_MODES"}
STRESS_MODES=${STRESS_MODES:-"stress jit0stress opt0stress"}
# The modes, by name. jit0 compiles every method at its first call (and
# java.base's boot with it), so nearly every instruction runs its
# template's slow path first; jit1 at its second, when the interpreter
# has resolved what the first call used, so the inline paths run; jit is
# the default threshold with the compiler thread. opt0, opt1 and opt are
# the same with the optimizing JIT instead (-Xjit:opt): at the first
# call, at the second, and at its own thresholds (5000 calls, or a hot
# loop through on-stack replacement), above template code.
flags() {
  case $1 in
    int) echo "-Xint" ;;
    jit0) echo "-Xjit:threshold=0,sync" ;;
    jit1) echo "-Xjit:threshold=1,sync" ;;
    jit) echo "-Xjit" ;;
    opt0) echo "-Xjit:opt,threshold=0,sync" ;;
    opt1) echo "-Xjit:opt=1,threshold=1,sync" ;;
    opt) echo "-Xjit:opt" ;;
    stress) echo "-Xint -Xgc:stress" ;;
    jit0stress) echo "-Xjit:threshold=0,sync -Xgc:stress" ;;
    jit1stress) echo "-Xjit:threshold=1,sync -Xgc:stress" ;;
    opt0stress) echo "-Xjit:opt,threshold=0,sync -Xgc:stress" ;;
    *) echo "one.sh: no mode $1" >&2; exit 2 ;;
  esac
}
run() {
  out=$1; shift
  timeout 120 "$@" -cp "$DIR/cls" "$C" > "$out" 2>&1
  echo "exit status $?" >> "$out"
}
mkdir -p "$DIR/hs"
run "$DIR/hs/$C.txt" java -Xint -XX:+UseSerialGC -Xmx64m
v="$C"
modes=$MODES
[ -n "$STRESS" ] && modes="$modes $STRESS_MODES"
for m in $modes; do
  mkdir -p "$DIR/$m"
  run "$DIR/$m/$C.txt" $CO $(flags "$m")
  if cmp -s "$DIR/hs/$C.txt" "$DIR/$m/$C.txt"; then v="$v $m=same"
  else v="$v $m=DIFF"; fi
done
grep -q '^exit status 124$' "$DIR"/*/"$C.txt" && v="$v TIMEOUT"
echo "$v"

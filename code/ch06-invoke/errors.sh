#!/bin/sh
# The errors a call can end in, on HotSpot's interpreter and on cortado.
# Call* programs were compiled against version 1 of the classes they use
# and run against version 2 (out/v2 first on the class path); the others
# break a rule at run time. For each: the first line of both, then
# whether the exception and its message are the same.
# Usage (on the VM): ./errors.sh [Class ...]   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
[ $# -gt 0 ] || set -- CallGone CallCount CallSecret CallThing CallPlain \
  CallTwice CallSize CallSide CallSideV CallInner NullCall CastFail ShapeStore
for c in "$@"; do
  case $c in
    Call*) cp=out/v2:out/v1 ;;
    *) cp=out/tests ;;
  esac
  java -Xint -XX:+UseSerialGC -cp $cp:out/hotspot $c > out/$c.hs 2>&1
  $CORTADO -cp $cp:out/standin $c > out/$c.co 2>&1
  hs=$(grep -m1 '^Exception in thread' out/$c.hs |
    sed 's/^Exception in thread "main" //')
  co=$(grep -m1 '^cortado: java' out/$c.co | sed 's/^cortado: //')
  echo "== $c"
  echo "HotSpot: $hs"
  echo "cortado: $co"
  # What HotSpot says about class loaders and modules, which cortado
  # does not have until chapter 8.
  bare=$(echo "$hs" | sed -e "s/ ([^()]* of loader 'app')//g" \
    -e "s/ (loader: 'app')//g")
  if [ "$hs" = "$co" ]; then
    echo "-> same"
  elif [ "$bare" = "$co" ]; then
    echo "-> same, but for HotSpot's class loader and module text"
  elif [ "${hs%%:*}" = "${co%%:*}" ]; then
    echo "-> same exception, different message"
  else
    echo "-> DIFFERENT"
  fi
done

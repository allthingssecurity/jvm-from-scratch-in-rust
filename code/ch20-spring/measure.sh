#!/bin/sh
# The chapter's measurements: every JVM below, N runs each of one.sh
# (time to the first answer, Spring's own line, RSS, wrk after a 10 s
# warm-up), on the exploded class path or (FAT=1) the fat jar. All
# HotSpot runs use the Serial collector, -Xmx256m as cortado; -Xshare:off
# unless the label says CDS.
# Usage (on the VM): ./measure.sh [N]   (default 3)
#   ONLY="cortado-int hs-c1"  just those labels
#   OPT_FLAGS=-Xjit:opt       also cortado's optimizing JIT (chapters 17
#                             and 18)
cd "$(dirname "$0")"
N=${1:-3}
OPT_FLAGS=${OPT_FLAGS:-}
H="-Xmx256m"
want() { [ -z "${ONLY:-}" ] || echo " $ONLY " | grep -q " $1 "; }
runs() {
  label=$1; shift
  want $label || return 0
  i=1
  while [ $i -le $N ]; do ./one.sh "$label #$i" "$@"; i=$((i + 1)); done
}
echo "== $( [ "${FAT:-}" = 1 ] && echo 'fat jar (-jar hello.jar)' ||
  echo 'exploded class path'), $N runs each"
runs hs-int java $H -Xshare:off -Xint
runs hs-c1 java $H -Xshare:off -XX:TieredStopAtLevel=1
runs hs-default java $H -Xshare:off
runs hs-default-cds java $H
runs cortado-int cortado $H -Xint
runs cortado-jit cortado $H -Xjit
# Chapters 17 and 18's optimizing JIT: OPT_FLAGS=-Xjit:opt
[ -n "$OPT_FLAGS" ] && runs cortado-opt cortado $H $OPT_FLAGS
exit 0

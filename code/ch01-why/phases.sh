#!/bin/sh
# HotSpot's own clock for the phases of starting up (-Xlog:startuptime),
# five runs per mode, then the median of each phase.
# Usage (on the VM): sh phases.sh
set -e
. ~/code/ch01-why/compile.sh
cd $W
mkdir -p $W/st
R="-XX:+UnlockDiagnosticVMOptions -XX:ArchiveRelocationMode=0"
for M in default Xshare:off "Xshare:off Xint" reloc0; do
  F=$(echo "$M" | sed "s/default//; s/Xshare:off/-Xshare:off/; s/Xint/-Xint/;
    s/reloc0/$R/")
  T=$(echo "$M" | tr ': ' '__')
  for i in 1 2 3 4 5; do
    java $GC $F -Xlog:startuptime:file=$W/st/$T-$i.txt -cp $W Hello \
      > /dev/null
  done
  echo "=== java $GC $F -Xlog:startuptime -cp . Hello (run 1 of 5)"
  sed 's/^/  /' $W/st/$T-1.txt
done
echo "=== median of 5 runs: phase, ms, (min-max), log time at the end"
python3 - $W/st <<'PY'
import glob, os, re, statistics, sys
d = sys.argv[1]
pat = re.compile(r"\[([\d.]+)s\]\[info\]\[startuptime\] (.*), ([\d.]+) secs")
for mode in ["default", "Xshare_off", "Xshare_off_Xint", "reloc0"]:
    runs = []
    for f in sorted(glob.glob(os.path.join(d, mode + "-*.txt"))):
        runs.append([pat.match(l).groups() for l in open(f) if pat.match(l)])
    print(f"--- {mode} ({len(runs)} runs)")
    for i, (_, name, _) in enumerate(runs[0]):
        ms = [float(r[i][2]) * 1000 for r in runs]
        at = [float(r[i][0]) * 1000 for r in runs]
        print(f"  {name:45s} {statistics.median(ms):6.1f} ms "
              f"({min(ms):5.1f}-{max(ms):5.1f})  ends at "
              f"{statistics.median(at):4.0f} ms")
PY
echo "=== when main's class is loaded and when the last class is loaded"
for S in on off; do
  for i in 1 2 3; do
    L=$W/st/cl-$S-$i.txt
    java $GC -Xshare:$S -Xlog:startuptime,class+load:file=$L -cp $W Hello \
      > /dev/null
    printf 'Xshare:%-3s run %d: Create VM ends %s, Hello loaded %s, last %s\n' \
      $S $i "$(grep 'Create VM' $L | sed 's/^\[\([^]]*\)\].*/\1/')" \
      "$(grep ' Hello source:' $L | sed 's/^\[\([^]]*\)\].*/\1/')" \
      "$(grep 'class,load' $L | tail -1 | sed 's/^\[\([^]]*\)\].*/\1/')"
  done
done
grep -E 'Create VM|class,load' $W/st/cl-off-1.txt | tail -5
echo "=== classes loaded during each phase (run 1; a class counts for the"
echo "    first phase that ends after it is loaded)"
python3 - $W/st/cl-on-1.txt $W/st/cl-off-1.txt <<'PY'
import re, sys
for f in sys.argv[1:]:
    print("---", f.split("/")[-1])
    n = 0
    for l in open(f):
        if "[class,load" in l:
            n += 1
        m = re.search(r"\[startuptime\] (.*), ([\d.]+) secs", l)
        if m and m.group(1) != "Create VM":
            print(f"  {m.group(1):45s} {n:4d}")
            n = 0
    print(f"  {'after Create VM (main class, main, exit)':45s} {n:4d}")
PY

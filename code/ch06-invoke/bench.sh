#!/bin/sh
# The cost of a call: CallNone does 20 million additions in a loop, the
# others make one call per addition (static, virtual, interface, and
# interface through the fifth of five interfaces). cortado against
# HotSpot's interpreter; the time per call is the difference from
# CallNone, divided by 20 million. Measure on an e2-standard-2.
# Usage (on the VM): ./bench.sh   (after ./build.sh and ./compile.sh)
set -e
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
JAVA="java -Xint -XX:+UseSerialGC -cp out/bench:out/hotspot"
for c in CallNone CallStatic CallVirtual CallInterface CallFifth; do
  hyperfine -N --warmup 2 --runs 5 --style none --export-json out/$c.json \
    -n cortado "$CORTADO -cp out/bench:out/standin $c" \
    -n "java -Xint" "$JAVA $c" > /dev/null
done
python3 - <<'PY'
import json
N = 20_000_000
rows = {}
for c in ["CallNone", "CallStatic", "CallVirtual", "CallInterface",
          "CallFifth"]:
    for r in json.load(open(f"out/{c}.json"))["results"]:
        rows[(c, r["command"])] = r
print(f"{'program':14} {'JVM':11} {'mean s':>8} {'stddev':>7} "
      f"{'min':>6} {'max':>6} {'ns/call':>8}")
for (c, jvm), r in rows.items():
    base = rows[("CallNone", jvm)]["mean"]
    per = "" if c == "CallNone" else f"{(r['mean'] - base) / N * 1e9:8.1f}"
    print(f"{c:14} {jvm:11} {r['mean']:8.3f} {r['stddev']:7.3f} "
          f"{r['min']:6.3f} {r['max']:6.3f} {per:>8}")
PY

#!/bin/sh
# The cost of an exception, 1,000,000 times: a new exception thrown to the
# caller (ThrowNew), the same exception each time (ThrowSame), the same
# one thrown ten frames down (ThrowDeep), and the two loops with nothing
# thrown (ThrowNone, DeepNone) to subtract. cortado against HotSpot's
# interpreter. cortado gets a 1 GB heap: it has no collector until
# chapter 13, and ThrowNew keeps a million exceptions. Measure on an
# e2-standard-2.
# Usage (on the VM): ./bench.sh   (after ./build.sh and ./compile.sh)
set -e
cd "$(dirname "$0")"
CORTADO="../cortado/target/release/cortado -Xmx1g"
JAVA="java -Xint -XX:+UseSerialGC -cp out/bench:out/hotspot"
for c in ThrowNone ThrowNew ThrowSame DeepNone ThrowDeep; do
  hyperfine -N --warmup 2 --runs 5 --style none --export-json out/$c.json \
    -n cortado "$CORTADO -cp out/bench:out/standin $c" \
    -n "java -Xint" "$JAVA $c" > /dev/null
done
python3 - <<'PY'
import json
N = 1_000_000
base = {"ThrowNew": "ThrowNone", "ThrowSame": "ThrowNone",
        "ThrowDeep": "DeepNone"}
rows = {}
for c in ["ThrowNone", "ThrowNew", "ThrowSame", "DeepNone", "ThrowDeep"]:
    for r in json.load(open(f"out/{c}.json"))["results"]:
        rows[(c, r["command"])] = r
print(f"{'program':10} {'JVM':11} {'mean s':>8} {'stddev':>7} "
      f"{'min':>6} {'max':>6} {'ns/throw':>9}")
for (c, jvm), r in rows.items():
    per = ""
    if c in base:
        b = rows[(base[c], jvm)]["mean"]
        per = f"{(r['mean'] - b) / N * 1e9:9.0f}"
    print(f"{c:10} {jvm:11} {r['mean']:8.3f} {r['stddev']:7.3f} "
          f"{r['min']:6.3f} {r['max']:6.3f} {per:>9}")
PY

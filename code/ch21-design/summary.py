#!/usr/bin/env python3
"""Chapter 21's one table: cortado against HotSpot, from earlier chapters'
results files. Measures nothing: it reads results/raw/ and computes
ratios.

    python3 summary.py

Each row names its file. A ratio is cortado over HotSpot's matching tier
(interpreter / -Xint, template JIT / C1, optimizing JIT / C2), so above 1
means cortado is slower or bigger; for requests per second it is HotSpot
over cortado, so that above 1 means the same.
"""
import math
import os
import re
import statistics
import subprocess

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
RAW = "results/raw/"


def read(name):
    p = os.path.join(ROOT, RAW, name)
    return open(p, encoding="utf-8").read(), RAW + name


def hyperfine_means(text):
    """{command: mean ms} from hyperfine's 'Benchmark N: cmd' / 'Time'."""
    out, cur = {}, None
    for ln in text.split("\n"):
        m = re.match(r"Benchmark \d+: (.*)", ln)
        if m:
            cur = m.group(1).strip()
        m = re.match(r"\s*Time \(mean ± σ\):\s+([\d.]+) ms ±\s+([\d.]+)", ln)
        if m and cur:
            out[cur] = (float(m.group(1)), float(m.group(2)))
    return out


def markdown_means(text, section):
    """{command: mean} from a hyperfine markdown table under '=== section'."""
    out, on = {}, False
    for ln in text.split("\n"):
        if ln.startswith("=== "):
            on = ln[4:].strip() == section
            continue
        m = re.match(r"\| `([^`]*)` \| ([\d.]+) ± ([\d.]+)", ln)
        if on and m:
            out[m.group(1)] = (float(m.group(2)), float(m.group(3)))
    return out


def awfy(text):
    warm = {}
    for ln in text.split("\n"):
        m = re.match(r"(\w+)\s+(cortado -Xint|cortado -Xjit|cortado opt|"
                     r"java -Xint|java C1|java C2)\s+[\d.]+\s+([\d.]+)", ln)
        if m:
            warm.setdefault(m.group(1), {})[m.group(2)] = float(m.group(3))
    return warm


def spring(text):
    """{config: [(first ms, rss KB, [req/s x3])...]} from measure.sh."""
    runs = {}
    for ln in text.split("\n"):
        m = re.match(r"([\w-]+) #\d+: first answer (\d+) ms, .*rss (\d+) KB,"
                     r" req/s ([\d. ]+), rss after", ln)
        if m:
            rps = [float(x) for x in m.group(4).split()]
            runs.setdefault(m.group(1), []).append(
                (int(m.group(2)), int(m.group(3)), rps))
    return runs


def row(what, c, h, ratio, src):
    print(f"{what:<48} {c:>22} {h:>22} {ratio:>7}   {src}")


def main():
    def rev(r):
        return subprocess.run(["git", "-C", ROOT, "rev-parse", "--short", r],
                              capture_output=True).stdout.decode().strip()
    print("# cortado against HotSpot, from the chapters' results files, by "
          "code/ch21-design/summary.py (nothing measured here); working "
          f"tree at HEAD {rev('HEAD')}")
    print(f"{'':<48} {'cortado':>22} {'HotSpot':>22} {'ratio':>7}   source")

    t, src = read("ch12-time-std2.txt")
    h = hyperfine_means(t)
    c = h["../cortado/target/release/cortado -cp out/tests Hello"]
    j = h["java -Xint -XX:+UseSerialGC -Xshare:off -cp out/tests Hello"]
    k = h["java -Xint -XX:+UseSerialGC -cp out/tests Hello"]
    print("== startup: Hello, whole process (hyperfine)")
    row("cortado (ch12) / -Xint -Xshare:off", f"{c[0]} ± {c[1]} ms",
        f"{j[0]} ± {j[1]} ms", f"{c[0] / j[0]:.2f}", src)
    row("cortado (ch12) / -Xint with CDS", f"{c[0]} ± {c[1]} ms",
        f"{k[0]} ± {k[1]} ms", f"{c[0] / k[0]:.2f}", src)

    t, src = read("ch18-bench-std2.txt")
    e = markdown_means(t, "Empty")
    print("== startup: Empty, whole process, each tier (hyperfine)")
    for cv, hv in (("cortado -Xint", "java -Xint"),
                   ("cortado -Xjit", "java -XX:TieredStopAtLevel=1"),
                   ("cortado -Xjit:opt", "java -XX:-TieredCompilation")):
        a, b = e[cv], e[hv]
        row(f"{cv} / {hv}", f"{a[0]} ± {a[1]} ms", f"{b[0]} ± {b[1]} ms",
            f"{a[0] / b[0]:.2f}", src)

    print("== footprint: Hello, max RSS")
    t, src = read("ch20-metadata-std2.txt")
    hello = int(re.search(r"Hello, max RSS: (\d+) KB", t).group(1))
    t2, src2 = read("ch10-time-std2.txt")
    hs = dict((cmd.strip(), int(kb)) for kb, cmd in
              re.findall(r"^(\d+) (java .*)$", t2, re.M))
    a = hs["java -Xint -XX:+UseSerialGC -Xshare:off"]
    b = hs["java -Xint -XX:+UseSerialGC"]
    row("cortado (ch20) / -Xint -Xshare:off", f"{hello:,} KB",
        f"{a:,} KB", f"{hello / a:.2f}", f"{src}; {src2}")
    row("cortado (ch20) / -Xint with CDS", f"{hello:,} KB",
        f"{b:,} KB", f"{hello / b:.2f}", f"{src}; {src2}")

    t, src = read("ch18-awfy-std2.txt")
    w = awfy(t)
    print("== peak: Are We Fast Yet, warm ms per iteration, 14 benchmarks")
    for cv, hv in (("cortado -Xint", "java -Xint"),
                   ("cortado -Xjit", "java C1"),
                   ("cortado opt", "java C2")):
        rs = sorted((w[b][cv] / w[b][hv], b) for b in w)
        gm = math.exp(statistics.fmean(math.log(r) for r, _ in rs))
        row(f"{cv} / {hv}: geometric mean", "", "", f"{gm:.1f}", src)
        row(f"  smallest ({rs[0][1]}), median, largest ({rs[-1][1]})", "",
            "", f"{rs[0][0]:.1f}", "")
        row("", "", "", f"{statistics.median(r for r, _ in rs):.1f}", "")
        row("", "", "", f"{rs[-1][0]:.1f}", "")

    t, src = read("ch20-measure-exploded-std2.txt")
    s = spring(t)
    print("== Spring Boot, exploded class path, -Xmx256m, 5 runs each")
    print("   first answer: median ms (range); RSS after the first answer: "
          "median MB (1,024 KB, rounded down); req/s: mean (range) of the 15 "
          "wrk runs, or of the five third runs for the optimizing JIT and "
          "HotSpot's default, after their second compilers have compiled")
    pairs = (("cortado-int", "hs-int"), ("cortado-jit", "hs-c1"),
             ("cortado-opt", "hs-default"))

    def stats(runs, third):
        first = [r[0] for r in runs]
        rps = [r[2][2] for r in runs] if third else \
            [x for r in runs for x in r[2]]
        return (statistics.median(first), min(first), max(first),
                statistics.median(r[1] for r in runs) // 1024,
                statistics.fmean(rps), min(rps), max(rps))

    for cv, hv in pairs:
        third = hv == "hs-default"
        cf, cf0, cf1, cm, cq, cq0, cq1 = stats(s[cv], third)
        hf, hf0, hf1, hm, hq, hq0, hq1 = stats(s[hv], third)
        row(f"{cv} / {hv}: first answer",
            f"{cf:,.0f} ({cf0:,}-{cf1:,})", f"{hf:,.0f} ({hf0:,}-{hf1:,})",
            f"{cf / hf:.2f}", src)
        row(f"{cv} / {hv}: req/s (HotSpot over cortado)",
            f"{cq:,.0f} ({cq0:,.0f}-{cq1:,.0f})",
            f"{hq:,.0f} ({hq0:,.0f}-{hq1:,.0f})", f"{hq / cq:.2f}", src)
        row(f"{cv} / {hv}: RSS", f"{cm:,.0f} MB", f"{hm:,.0f} MB",
            f"{cm / hm:.2f}", src)

if __name__ == "__main__":
    main()

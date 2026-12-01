"""Summarize measure.sh's lines: per label, the range and median of the
time to the first answer, Spring's own two times, RSS before and after
the load, and wrk's requests per second (every measured wrk run of
every process). Usage: python3 table.py results-file
"""
import re
import statistics
import sys

LINE = re.compile(
    r"^(\S+) #\d+: first answer (\d+) ms, spring ([\d.]+) s "
    r"\(process ([\d.]+) s\), rss (\d+) KB, req/s([\d. ]*), "
    r"rss after (\d+) KB")
runs = {}
for line in open(sys.argv[1]):
    m = LINE.match(line)
    if not m:
        continue
    label = m.group(1)
    r = runs.setdefault(label, {k: [] for k in
                                ("ms", "spring", "proc", "rss", "rps",
                                 "rss2")})
    r["ms"].append(int(m.group(2)))
    r["spring"].append(float(m.group(3)))
    r["proc"].append(float(m.group(4)))
    r["rss"].append(int(m.group(5)) // 1024)
    r["rps"] += [float(x) for x in m.group(6).split()]
    r["rss2"].append(int(m.group(7)) // 1024)


def show(v, fmt="{:.0f}"):
    if not v:
        return "-"
    lo, hi, med = min(v), max(v), statistics.median(v)
    return f"{fmt.format(med)} ({fmt.format(lo)}-{fmt.format(hi)})"


print("label: first answer ms | Started s | process s | RSS MB | "
      "req/s | RSS after MB  (median (min-max))")
for label, r in runs.items():
    print(f"{label}: {show(r['ms'])} | {show(r['spring'], '{:.2f}')} | "
          f"{show(r['proc'], '{:.2f}')} | {show(r['rss'])} | "
          f"{show(r['rps'])} | {show(r['rss2'])}  [{len(r['ms'])} runs]")

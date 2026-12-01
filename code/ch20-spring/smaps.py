"""Where a process's resident memory is: /proc/PID/smaps, grouped.

Thread stacks are the mappings that hold a thread's stack pointer
(/proc/PID/task/*/syscall); anonymous mappings at least HEAP bytes
long are the Java heap; files are grouped by name. Usage:
  python3 smaps.py PID [HEAP_BYTES]
"""
import glob
import os
import sys

pid = sys.argv[1]
heap_min = int(sys.argv[2]) if len(sys.argv) > 2 else 1 << 62
maps = []
cur = None
for line in open(f"/proc/{pid}/smaps"):
    f = line.split()
    if "-" in f[0] and not f[0].endswith(":"):
        lo, hi = (int(x, 16) for x in f[0].split("-"))
        cur = {"lo": lo, "hi": hi, "perm": f[1],
               "path": f[5] if len(f) > 5 else "", "rss": 0}
        maps.append(cur)
    elif f[0] == "Rss:":
        cur["rss"] = int(f[1])
sps = []
for t in glob.glob(f"/proc/{pid}/task/*/syscall"):
    try:
        w = open(t).read().split()
    except OSError:
        continue
    if len(w) >= 2 and w[-2].startswith("0x"):
        sps.append(int(w[-2], 16))


def kind(m):
    p = m["path"]
    if p == "[stack]" or any(m["lo"] <= s < m["hi"] for s in sps):
        return "thread stacks"
    if p == "[heap]":
        return "malloc (brk heap)"
    if p.startswith("/"):
        return "file " + os.path.basename(p)
    if p:
        return p
    if m["hi"] - m["lo"] >= heap_min:
        return "Java heap (one mapping)"
    return "other anonymous (malloc arenas, mmap)"


groups = {}
for m in maps:
    k = kind(m)
    g = groups.setdefault(k, [0, 0, 0])
    g[0] += m["rss"]
    g[1] += (m["hi"] - m["lo"]) // 1024
    g[2] += 1
total = sum(g[0] for g in groups.values())
print(f"{'resident KB':>12} {'mapped KB':>12} {'maps':>5}  what")
for k, g in sorted(groups.items(), key=lambda kv: -kv[1][0]):
    if g[0] >= 1024:
        print(f"{g[0]:>12,} {g[1]:>12,} {g[2]:>5}  {k}")
print(f"{total:>12,} {'':>12} {len(maps):>5}  in all ({len(sps)} threads)")

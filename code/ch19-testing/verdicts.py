"""Compare cortado's and HotSpot's verdicts on the same mutated class
files (verifycmp.sh). Usage: python3 -I verdicts.py CORTADO HOTSPOT"""
import sys
from collections import Counter


def load(path):
    v = {}
    for line in open(path, encoding="utf-8", errors="replace"):
        name, _, verdict = line.rstrip("\n").partition(" ")
        v[name] = verdict
    return v


def kind(v):
    return "accept" if v == "ok" else v.split(":")[0]


co, hs = load(sys.argv[1]), load(sys.argv[2])
cats, pairs, examples = Counter(), Counter(), {}
for name in sorted(co):
    c, h = co[name], hs.get(name, "missing")
    if c == h:
        cat = "same verdict, same message" if c != "ok" else "both accept"
    elif kind(c) == kind(h):
        same_head = c.split(" | ")[0] == h.split(" | ")[0]
        cat = ("same error, same headline, other details" if same_head
               else "same error, other message")
    else:
        cat = "different verdict"
        pairs[(kind(c), kind(h))] += 1
    cats[cat] += 1
    examples.setdefault(cat, []).append((name, c, h))
print("class files: %d" % len(co))
for cat, n in cats.most_common():
    print("  %-42s %5d" % (cat, n))
print("different verdicts (cortado / HotSpot):")
for (c, h), n in pairs.most_common():
    print("  %-40s %-40s %4d" % (c, h, n))
for cat in ("different verdict", "same error, other message",
            "same error, same headline, other details"):
    for name, c, h in examples.get(cat, [])[:12]:
        print("-- %s %s\n   cortado: %s\n   HotSpot: %s" % (cat, name, c[:300],
                                                          h[:300]))

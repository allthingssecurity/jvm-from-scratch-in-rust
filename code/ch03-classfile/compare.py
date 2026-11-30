"""Compare javap and cjavap output class by class.

Both outputs are many classes in a row; each class starts with a line
"Classfile PATH". Prints how many classes are identical and, for each
class that is not, the first line where the two differ. All differing
lines go to DIFFS.
Usage: python3 -I compare.py JAVAP.txt CJAVAP.txt DIFFS.txt
"""
import sys


def classes(path):
    out, name, lines = {}, None, []
    with open(path, encoding="utf-8", errors="surrogateescape") as f:
        for line in f:
            if line.startswith("Classfile "):
                if name:
                    out[name] = lines
                name, lines = line[10:].rstrip("\n"), []
            lines.append(line.rstrip("\n"))
    if name:
        out[name] = lines
    return out


j, c = classes(sys.argv[1]), classes(sys.argv[2])
same = [n for n in j if c.get(n) == j[n]]
print(f"javap printed {len(j)} classes, cjavap {len(c)}")
print(f"identical: {len(same)}")
print(f"different: {len(j) - len(same)}")
with open(sys.argv[3], "w") as out:
    for n in j:
        if c.get(n) == j[n]:
            continue
        a, b = j[n], c.get(n, [])
        diff = [(k, x, y) for k, (x, y) in enumerate(zip(a, b)) if x != y]
        if len(a) != len(b):
            diff.append((min(len(a), len(b)), f"<{len(a)} lines>",
                         f"<{len(b)} lines>"))
        print(f"{n}: {len(diff)} lines differ")
        for k, x, y in diff[:1]:
            print(f"  line {k + 1}\n    javap:  {x}\n    cjavap: {y}")
        for k, x, y in diff:
            out.write(f"{n}:{k + 1}\n  javap:  {x}\n  cjavap: {y}\n")

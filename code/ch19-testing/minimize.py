"""Shrink a generated program that cortado and HotSpot run differently
to a few lines that still do. Delta debugging (Zeller's ddmin) on lines:
remove chunks of lines, halving the chunk size, keeping every removal
after which javac still compiles the program and the two JVMs still
disagree in the same way. Lines are removed only inside methods, never
the class's own lines, so most candidates still compile.

Usage (on the VM): python3 -I minimize.py SRC.java OUT.java [CORTADO-FLAG...]
HotSpot runs with -Xint -XX:+UseSerialGC and $HOTSPOT_FLAGS (default
-Xmx64m, as in one.sh). With KEEP=text, a candidate is kept when
HotSpot's output contains `text` instead (for a program that javac
compiles and HotSpot refuses, whatever cortado does).
"""
import os
import re
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
CORTADO = os.path.join(HERE, "..", "cortado", "target", "release", "cortado")


def run(cmd):
    try:
        p = subprocess.run(cmd, capture_output=True, text=True,
                           errors="replace", timeout=120)
        return p.stdout + p.stderr + "exit status %d\n" % p.returncode
    except subprocess.TimeoutExpired:
        return "timeout\n"


def outcome(lines, cls, flags, work):
    """None if javac refuses the program; else the two outputs."""
    src = os.path.join(work, cls + ".java")
    open(src, "w").write("".join(lines))
    out = os.path.join(work, "cls")
    shutil.rmtree(out, ignore_errors=True)
    os.makedirs(out)
    c = subprocess.run(["javac", "-g", "-nowarn", "-d", out, src],
                       capture_output=True)
    if c.returncode != 0:
        return None
    extra = os.environ.get("HOTSPOT_FLAGS", "-Xmx64m").split()
    hs = run(["java", "-Xint", "-XX:+UseSerialGC"] + extra + ["-cp", out, cls])
    co = run([CORTADO] + flags + ["-cp", out, cls])
    return hs, co


def signature(hs, co):
    """How the runs differ: cortado's first line that HotSpot does not
    print, with numbers taken out."""
    h = set(hs.splitlines())
    for line in co.splitlines():
        if line not in h:
            return re.sub(r"\d+", "#", line)[:100]
    return "missing output"


def same(r, want):
    keep = os.environ.get("KEEP")
    if keep:
        return keep in r[0]
    return r[0] != r[1] and signature(*r) == want


def main():
    src, dst, flags = sys.argv[1], sys.argv[2], sys.argv[3:]
    cls = os.path.basename(src)[:-5]
    lines = open(src).readlines()
    work = tempfile.mkdtemp()
    r = outcome(lines, cls, flags, work)
    if r is None or (r[0] == r[1] and not os.environ.get("KEEP")):
        sys.exit("%s: the two JVMs agree (or javac refuses it)" % src)
    want = os.environ.get("KEEP") or signature(*r)
    print("difference: %s" % want)
    # Lines inside methods: indented by eight spaces or more.
    removable = lambda i: lines[i].startswith("        ")
    tries = 0
    chunk = max(1, len(lines) // 2)
    while chunk >= 1:
        i = 0
        while i < len(lines):
            idx = [k for k in range(i, min(i + chunk, len(lines)))
                   if removable(k)]
            if not idx:
                i += chunk
                continue
            cand = [l for k, l in enumerate(lines) if k not in idx]
            tries += 1
            r = outcome(cand, cls, flags, work)
            if r is not None and same(r, want):
                lines = cand
            else:
                i += chunk
        chunk //= 2
    open(dst, "w").writelines(lines)
    print("%d lines -> %d lines in %d tries: %s" % (
        len(open(src).readlines()), len(lines), tries, dst))
    r = outcome(lines, cls, flags, work)
    print("HotSpot:\n" + r[0] + "cortado:\n" + r[1])


main()

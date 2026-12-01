"""A slice of the JDK's own tests (jtreg, tag jdk-21+35), run without
jtreg: each test whose header asks only for `@run main Class [args]`
(or main/othervm with nothing but -X/-XX flags) is compiled with javac
and run on HotSpot (-Xint, Serial) and on cortado. Both get the test's
-Xmx and -Xms, or -Xmx512m; its other flags are HotSpot's own (JIT,
logging, -Xss) and are dropped. A jtreg main test passes when main
returns: exit status 0.

Usage (on the VM): python3 -I jtreg.py JDK_TESTS OUT DIR [DIR...]
  JDK_TESTS: the sparse checkout's root; DIR: test folders under it.
  CORTADO_FLAGS in the environment: cortado's mode (-Xjit:threshold=0,sync
  runs every test with every method compiled); -Xint if unset.
Writes OUT/table.txt (one line a test) and prints a summary.
"""
import os
import re
import subprocess
import sys
import time

CORTADO = os.path.join(os.path.dirname(os.path.abspath(__file__)),
                       "..", "cortado", "target", "release", "cortado")
HOTSPOT = ["java", "-Xint", "-XX:+UseSerialGC"]
MODE = os.environ.get("CORTADO_FLAGS", "-Xint").split()
TIMEOUT = 60
SKIP_TAGS = ("@library", "@modules", "@build", "@compile", "@requires",
             "@enablePreview", "@ignore", "@key")


def header(text):
    """The tags of the first comment with @test, as (tag, rest) pairs."""
    m = re.search(r"/\*(.*?@test.*?)\*/", text, re.S)
    if not m:
        return None
    tags, cur = [], None
    for line in m.group(1).splitlines():
        line = line.strip().lstrip("*").strip()
        t = re.match(r"(@\w+)\s*(.*)", line)
        if t:
            cur = [t.group(1), t.group(2)]
            tags.append(cur)
        elif cur is not None and line:
            cur[1] += " " + line
    return tags


def runnable(path):
    """(class, args, dropped options) if the test is a plain main test,
    else (None, reason)."""
    text = open(path, encoding="utf-8", errors="replace").read()
    if re.search(r"^\s*package\s", text, re.M):
        return None, "package"
    tags = header(text)
    if tags is None:
        return None, "no @test"
    if sum(1 for t in tags if t[0] == "@test") > 1:
        return None, "several @test"
    for t, _ in tags:
        if t in SKIP_TAGS:
            return None, t
    runs = [r for t, r in tags if t == "@run"]
    if len(runs) != 1:
        return None, "%d @run" % len(runs)
    words = runs[0].split()
    kind, rest = words[0], words[1:]
    if not re.fullmatch(r"main(/othervm)?(/timeout=\d+)?", kind):
        return None, kind.split("/")[0]
    dropped, heap = [], []
    while rest and rest[0].startswith("-"):
        o = rest.pop(0)
        if not re.match(r"-X", o):
            return None, "option " + o
        if re.match(r"-Xm[xs]\d+[kmgKMG]?$", o):
            heap.append(o)
        else:
            dropped.append(o)
    if not rest:
        return None, "no class"
    if not any(h.startswith("-Xmx") for h in heap):
        heap.append("-Xmx512m")
    return (rest[0], rest[1:], dropped, heap), None


def run(cmd, cwd):
    t = time.time()
    try:
        p = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True,
                           errors="replace", timeout=TIMEOUT)
        return p.returncode, p.stdout + p.stderr, time.time() - t
    except subprocess.TimeoutExpired:
        return "timeout", "", TIMEOUT


def why(out):
    """The first line that says why a run failed."""
    for pat in (r"cortado: .*", r"panicked at .*",
                r"Exception in thread .*", r"Error: .*", r"\S+Exception: .*",
                r"\S+Error: .*"):
        m = re.search(pat, out)
        if m:
            return m.group(0)[:160]
    lines = [l for l in out.splitlines() if l.strip()]
    return lines[-1][:160] if lines else ""


def main():
    root, outdir, dirs = sys.argv[1], sys.argv[2], sys.argv[3:]
    os.makedirs(outdir, exist_ok=True)
    tests, skipped = [], {}
    for d in dirs:
        for base, _, files in sorted(os.walk(os.path.join(root, d))):
            for f in sorted(files):
                if not f.endswith(".java"):
                    continue
                p = os.path.join(base, f)
                r, reason = runnable(p)
                if r is None:
                    skipped[reason] = skipped.get(reason, 0) + 1
                elif r[0] == f[:-5]:
                    tests.append((p, r))
                else:
                    skipped["helper"] = skipped.get("helper", 0) + 1
    print("eligible tests: %d" % len(tests))
    print("skipped: " + ", ".join("%s %d" % kv for kv in
                                  sorted(skipped.items(), key=lambda x: -x[1])))
    table = open(os.path.join(outdir, "table.txt"), "w")
    counts = {}
    for p, (cls, args, dropped, heap) in tests:
        name = os.path.relpath(p, root)
        cls_dir = os.path.join(outdir, "classes", name[:-5])
        os.makedirs(cls_dir, exist_ok=True)
        c = subprocess.run(["javac", "-g", "-nowarn", "-d", cls_dir,
                            "-sourcepath", os.path.dirname(p), p],
                           capture_output=True, text=True)
        if c.returncode != 0:
            verdict = ("javac", "-", "-", c.stderr.splitlines()[0][:120]
                       if c.stderr else "")
        else:
            # What jtreg tells a test about where it is.
            props = heap + ["-Dtest.src=" + os.path.dirname(p),
                            "-Dtest.classes=" + cls_dir]
            hs, hs_out, hs_t = run(HOTSPOT + props + ["-cp", cls_dir, cls]
                                   + args, os.path.dirname(p))
            co, co_out, co_t = run([CORTADO] + MODE + props
                                   + ["-cp", cls_dir, cls] + args,
                                   os.path.dirname(p))
            if hs != 0:
                verdict = ("hotspot-fails", hs, co, why(hs_out))
            elif co == 0:
                verdict = ("pass", "%.1fs" % hs_t, "%.1fs" % co_t, "")
            else:
                verdict = ("FAIL", hs, co, why(co_out))
        counts[verdict[0]] = counts.get(verdict[0], 0) + 1
        line = "%-14s %-70s %s %s %s" % (verdict[0], name, verdict[1],
                                         verdict[2], verdict[3])
        if dropped:
            line += "  [dropped: %s]" % " ".join(dropped)
        print(line, file=table, flush=True)
    table.close()
    print("; ".join("%s %d" % kv for kv in sorted(counts.items())))


main()

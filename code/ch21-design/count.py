#!/usr/bin/env python3
"""Count what cortado cost: lines of Rust, unsafe code, tests, Java programs.

Reads files only (from git, or from the working tree): nothing is built or
run, so it runs on any machine with git and Python 3.

    python3 count.py              cortado in the working tree, per module
    python3 count.py REF          cortado at a tag, branch or commit
    python3 count.py --growth NAME=REF[@BASE] ...
                                  one row per snapshot, for growth.sh

Lines are physical lines of the .rs files under code/cortado/ (target/ left
out). A comment line is one whose first characters are //. Test lines are
whole test files (tests.rs, *_tests.rs, src/tests/) and the body of every
`#[cfg(test)] mod name {` block, which rustfmt closes with a `}` in column 1.
An unsafe block is `unsafe {`; `unsafe fn name` and `unsafe impl` are
counted apart. A block counts as explained when a `// SAFETY:` comment is
on its line or one of the 8 lines above (one comment may cover a run of
blocks, as in jni.rs).
"""
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
CORTADO = "code/cortado/"

UNSAFE_BLOCK = re.compile(r"\bunsafe\s*\{")
UNSAFE_FN = re.compile(r"\bunsafe\s+(extern\s+\"[^\"]*\"\s+)?fn\s+\w")
UNSAFE_IMPL = re.compile(r"\bunsafe\s+impl\b")
SAFETY = re.compile(r"//\s*SAFETY:")
TEST = re.compile(r"^\s*#\[test\]")
IGNORE = re.compile(r"^\s*#\[ignore")
CFG_TEST = re.compile(r"^\s*#\[cfg\(test\)\]\s*$")
MOD_OPEN = re.compile(r"^mod\s+\w+\s*\{\s*$")
WINDOW = 8


def git(*args, data=None):
    return subprocess.run(["git", "-C", ROOT, *args], input=data,
                          capture_output=True, check=True).stdout


def files_at(ref):
    """{path: text} for every file under code/ at REF (None: working tree)."""
    if ref is None:
        out = {}
        base = os.path.join(ROOT, "code")
        for d, subdirs, names in os.walk(base):
            subdirs[:] = [s for s in subdirs if s != "target"
                          and not s.startswith(".")]
            for n in names:
                p = os.path.join(d, n)
                rel = os.path.relpath(p, ROOT)
                out[rel] = None  # read lazily
        return out
    names = git("ls-tree", "-r", "-z", "--name-only", ref, "--",
                "code").decode().split("\0")
    return {n: None for n in names if n}


def read(ref, paths):
    """Contents of PATHS at REF, as text."""
    if ref is None:
        return {p: open(os.path.join(ROOT, p), encoding="utf-8").read()
                for p in paths}
    req = "".join(f"{ref}:{p}\n" for p in paths).encode()
    raw = git("cat-file", "--batch", data=req)
    out, i = {}, 0
    for p in paths:
        nl = raw.index(b"\n", i)
        size = int(raw[i:nl].split()[2])
        out[p] = raw[nl + 1:nl + 1 + size].decode("utf-8")
        i = nl + 1 + size + 1
    return out


def is_test_file(path):
    b = os.path.basename(path)
    return b == "tests.rs" or b.endswith("_tests.rs") or "/src/tests/" in path


def count_file(path, text):
    lines = text.split("\n")
    if lines and lines[-1] == "":
        lines.pop()
    c = dict(lines=len(lines), code=0, comment=0, blank=0, test=0,
             blocks=0, test_blocks=0, fns=0, impls=0, safety=0,
             unexplained=0, tests=0, ignored=0)
    whole_test = is_test_file(path)
    in_test, pending_cfg = False, False
    for i, ln in enumerate(lines):
        s = ln.strip()
        if CFG_TEST.match(ln):
            pending_cfg = True
        elif pending_cfg and MOD_OPEN.match(ln):
            in_test, pending_cfg = True, False
        elif s and not s.startswith("#["):
            pending_cfg = False
        testline = whole_test or in_test
        if in_test and ln == "}":
            in_test = False
        if not s:
            c["blank"] += 1
            continue
        if testline:
            c["test"] += 1
        if s.startswith("//"):
            c["comment"] += 1
            if SAFETY.search(s):
                c["safety"] += 1
            continue
        c["code"] += 1
        code = ln.split("//")[0] if "//" in ln and '"' not in ln else ln
        n = len(UNSAFE_BLOCK.findall(code))
        if n:
            c["blocks"] += n
            if testline:
                c["test_blocks"] += n
            seen = any(SAFETY.search(lines[k])
                       for k in range(max(0, i - WINDOW), i + 1))
            if not seen:
                c["unexplained"] += n
        if SAFETY.search(ln):  # a SAFETY comment at the end of a line
            c["safety"] += 1
        c["fns"] += len(UNSAFE_FN.findall(code))
        c["impls"] += len(UNSAFE_IMPL.findall(code))
        if TEST.match(ln):
            c["tests"] += 1
        if IGNORE.match(ln):
            c["ignored"] += 1
    return c


def add(a, b):
    for k, v in b.items():
        a[k] = a.get(k, 0) + v
    return a


def java_programs(names):
    """The .java files of the chapter folders (code/chNN-*/), probe left out."""
    return sorted(n for n in names if n.endswith(".java")
                  and re.match(r"code/ch(0[1-9]|[1-9]\d)-", n))


def scripts(names):
    return sorted(n for n in names if re.match(r"code/ch\d\d-[^/]+/", n)
                  and n.endswith((".sh", ".py")))


def survey(ref):
    names = files_at(ref)
    rs = sorted(n for n in names if n.startswith(CORTADO)
                and n.endswith(".rs") and "/target/" not in n)
    texts = read(ref, rs)
    per = {}
    for p in rs:
        per[p[len(CORTADO):]] = count_file(p, texts[p])
    return per, java_programs(names), scripts(names)


def crate_of(path):
    return path.split("/")[0]


def module_of(path):
    """vm/src/natives/nio.rs -> natives/nio.rs; jit/src/asm.rs -> asm.rs."""
    parts = path.split("/")
    return "/".join(parts[2:]) if len(parts) > 2 and parts[1] == "src" \
        else "/".join(parts[1:])


def describe(ref):
    if ref is None:
        head = git("rev-parse", "--short", "HEAD").decode().strip()
        return f"the working tree (HEAD {head})"
    full = git("rev-parse", "--short", ref + "^{commit}").decode().strip()
    return f"{ref} (commit {full})"


COLS = ["lines", "code", "comment", "test", "blocks", "fns", "impls",
        "safety", "unexplained", "tests"]
HEAD = ["lines", "code", "comment", "test", "unsafe{}", "fn", "impl",
        "SAFETY", "no-SAFETY", "#[test]"]


def fmt_row(name, c, w=34):
    return f"{name:<{w}}" + "".join(f"{c.get(k, 0):>10,}" for k in COLS)


def report(ref):
    per, java, sh = survey(ref)
    print(f"# cortado counted at {describe(ref)}, by code/ch21-design/count.py")
    print(f"{'':<34}" + "".join(f"{h:>10}" for h in HEAD))
    crates = {}
    for p, c in per.items():
        crates.setdefault(crate_of(p), {})
        add(crates[crate_of(p)], c)
    total = {}
    for cr in sorted(crates, key=lambda k: -crates[k]["lines"]):
        add(total, crates[cr])
        print(fmt_row(f"crate {cr}", crates[cr]))
    print(fmt_row("all crates", total))
    natives = {}
    for p, c in per.items():
        if "/natives/" in p:
            add(natives, c)
    if natives:
        print(fmt_row("of which vm/src/natives/", natives))
    print()
    print("== modules with unsafe code (#![allow(unsafe_code)])")
    print(f"{'':<34}" + "".join(f"{h:>10}" for h in HEAD))
    for p in sorted(per, key=lambda k: -per[k]["blocks"]):
        if per[p]["blocks"] or per[p]["fns"] or per[p]["impls"]:
            print(fmt_row(p, per[p]))
    print()
    print("== every module, largest first")
    print(f"{'':<34}" + "".join(f"{h:>10}" for h in HEAD))
    for p in sorted(per, key=lambda k: -per[k]["lines"]):
        print(fmt_row(p, per[p]))
    print()
    ign = total.get("ignored", 0)
    print(f"unit tests: {total['tests']} #[test] functions, {ign} #[ignore]")
    print(f"unsafe blocks in test code: {total['test_blocks']}")
    print(f"Java programs in the chapter folders: {len(java)}")
    print(f"scripts (.sh, .py) in the chapter folders: {len(sh)}")


def warstories(chapter, ref):
    """Stories in results/raw/warstories-chNN.md: numbered items if the file
    has them, else its second-level headings. The working tree's file is
    used when it exists, else the file at REF."""
    path = f"results/raw/warstories-{chapter}.md"
    full = os.path.join(ROOT, path)
    if os.path.exists(full):
        text = open(full, encoding="utf-8").read()
    else:
        try:
            text = git("show", f"{ref}:{path}").decode()
        except subprocess.CalledProcessError:
            return 0
    items = re.findall(r"^\d+\.\s", text, re.M)
    if items:
        return len(items)
    return len(re.findall(r"^##\s", text, re.M))


UNSAFE_MODULES = ["vm/src/heap.rs", "vm/src/jni.rs", "vm/src/signals.rs",
                  "vm/src/jit_rt.rs", "vm/src/safepoint.rs",
                  "jit/src/cache.rs", "vm/src/os.rs",
                  "cfuzz/src/coverage.rs"]


def growth(specs):
    rows = []
    for spec in specs:
        name, _, ref = spec.partition("=")
        ref = ref or name
        ref, _, base = ref.partition("@")
        per, java, sh = survey(ref)
        total = {}
        crates = {}
        for p, c in per.items():
            add(total, c)
            crates.setdefault(crate_of(p), 0)
            crates[crate_of(p)] += c["lines"]
        unsafe = {m: per[m]["blocks"] for m in per if per[m]["blocks"]}
        rows.append(dict(name=name, ref=ref, base=base, total=total,
                         crates=crates, unsafe=unsafe, java=len(java),
                         sh=len(sh), stories=warstories(name, ref),
                         commit=describe(ref)))
    print("# cortado's growth, counted at each snapshot by "
          "code/ch21-design/count.py --growth (growth.sh)")
    for r in rows:
        mark = "  (not a snapshot tag)" \
            if r["ref"] != r["name"] else ""
        print(f"# {r['name']}: {r['commit']}{mark}")
    print()
    print("== growth")
    hdr = ["chapter", "lines", "code", "test", "unsafe{}", "SAFETY",
           "no-SAFETY", "#[test]", "java", "scripts", "stories"]
    print("".join(f"{h:>10}" for h in hdr))
    for r in rows:
        t = r["total"]
        vals = [t["lines"], t["code"], t["test"], t["blocks"], t["safety"],
                t["unexplained"], t["tests"], r["java"], r["sh"],
                r["stories"]]
        print(f"{r['name']:>10}" + "".join(f"{v:>10,}" for v in vals))
    by = {r["name"]: r for r in rows}
    drafts = [r for r in rows if r["base"]]
    if drafts:
        print()
        print("== against the snapshot named after @")
        print("".join(f"{h:>10}" for h in hdr[:8]))
        for r in drafts:
            b = by.get(r["base"])
            if b is None:
                per, _, _ = survey(r["base"])
                bt = {}
                for c in per.values():
                    add(bt, c)
            else:
                bt = b["total"]
            t = r["total"]
            d = [t[k] - bt[k] for k in ("lines", "code", "test", "blocks",
                                        "safety", "unexplained", "tests")]
            label = f"{r['name']}-{r['base']}"
            print(f"{label:>10}" + "".join(f"{v:>+10,}" for v in d))
    names = sorted({c for r in rows for c in r["crates"]},
                   key=lambda c: -max(r["crates"].get(c, 0) for r in rows))
    print()
    print("== lines per crate")
    print(f"{'chapter':>10}" + "".join(f"{c:>10}" for c in names))
    for r in rows:
        print(f"{r['name']:>10}" + "".join(
            f"{r['crates'].get(c, 0):>10,}" for c in names))
    mods = [m for m in UNSAFE_MODULES
            if any(m in r["unsafe"] for r in rows)]
    mods += sorted({m for r in rows for m in r["unsafe"]} - set(mods))
    print()
    print("== unsafe blocks per module")
    short = [os.path.basename(m)[:-3] for m in mods]
    print(f"{'chapter':>10}" + "".join(f"{s:>10}" for s in short))
    for r in rows:
        print(f"{r['name']:>10}" + "".join(
            f"{r['unsafe'].get(m, 0):>10,}" for m in mods))


def main():
    a = sys.argv[1:]
    if a and a[0] == "--growth":
        growth(a[1:])
    else:
        report(a[0] if a else None)


if __name__ == "__main__":
    main()

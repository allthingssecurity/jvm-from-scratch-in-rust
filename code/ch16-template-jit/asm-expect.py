#!/usr/bin/env python3
"""Fill in the bytes GNU `as` makes for each case of jit/src/asm_tests.rs.

Each case is a quoted line of Intel syntax, then on a later line its
bytes in brackets. This assembles every quoted line on its own with
`as --64` and rewrites the brackets, so the unit tests compare our
assembler with GNU's without needing `as` themselves.
Usage (on the VM): python3 asm-expect.py ../cortado/jit/src/asm_tests.rs
"""
import os
import re
import subprocess
import sys
import tempfile

CASE = re.compile(r'^\s*"([^"]+)"(\s*@\s*\w+)?\s*=>')
BYTES = re.compile(r'^(\s*)\[[0-9a-fx, ]*\];\s*$')


def assemble(text, tmp):
    src = os.path.join(tmp, "t.s")
    obj = os.path.join(tmp, "t.o")
    binf = os.path.join(tmp, "t.bin")
    with open(src, "w") as f:
        f.write(".intel_syntax noprefix\n" + text + "\n")
    subprocess.run(["as", "--64", "-o", obj, src], check=True)
    subprocess.run(["objcopy", "-O", "binary", "--only-section=.text",
                    obj, binf], check=True)
    with open(binf, "rb") as f:
        return f.read()


def main(path):
    lines = open(path).read().split("\n")
    text = None
    n = 0
    with tempfile.TemporaryDirectory() as tmp:
        for i, line in enumerate(lines):
            m = CASE.match(line)
            if m:
                text = m.group(1)
                continue
            m = BYTES.match(line)
            if m and text is not None:
                b = assemble(text, tmp)
                lines[i] = m.group(1) + "[" + ", ".join(
                    "0x%02x" % x for x in b) + "];"
                print("%-42s %s" % (text, b.hex(" ")))
                text = None
                n += 1
    open(path, "w").write("\n".join(lines))
    print("%d cases" % n)


main(sys.argv[1])

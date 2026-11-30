"""Make three broken copies of a class file: cut short, a constant pool
index out of range, and a string that is UTF-8 but not modified UTF-8.
Usage: python3 -I break.py Hello.class OUTDIR"""
import os, sys

good = open(sys.argv[1], "rb").read()
out = sys.argv[2]


def save(kind, data):
    os.makedirs(os.path.join(out, kind), exist_ok=True)
    with open(os.path.join(out, kind, "Hello.class"), "wb") as f:
        f.write(data)


# 1. The first 100 bytes only: the file ends inside the constant pool.
save("truncated", good[:100])
# 2. Constant #1 (bytes 10-14) is a Methodref; point its class at #99.
assert good[10] == 10, "expected a Methodref first"
save("badindex", good[:11] + b"\x00\x63" + good[13:])
# 3. The Utf8 "Hello" becomes "\U0001F600o": the emoji in standard UTF-8
#    (4 bytes), which modified UTF-8 writes as two 3-byte surrogates.
i = good.index(b"\x01\x00\x05Hello")
save("badutf8", good[:i + 3] + "\U0001F600o".encode() + good[i + 8:])

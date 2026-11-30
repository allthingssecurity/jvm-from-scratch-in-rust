#!/usr/bin/env python3
"""Write the class files javac will not: methods whose bytecode breaks
the verifier's rules on purpose. Each replaces a stub of the same name
(java/stubs/) that javac compiled, so that the programs that call it
(java/crafted/) compile against a normal class.
Usage: craft.py OUTDIR"""
import struct
import sys


class Pool:
    """A constant pool that hands out indexes (JVMS 4.4)."""
    def __init__(self):
        self.entries, self.index = [], {}

    def add(self, key, data):
        if key not in self.index:
            self.entries.append(data)
            self.index[key] = len(self.entries)
        return self.index[key]

    def utf8(self, s):
        b = s.encode()
        return self.add(("utf8", s), b"\x01" + struct.pack(">H", len(b)) + b)

    def cls(self, name):
        return self.add(("class", name), b"\x07" + struct.pack(">H", self.utf8(name)))

    def nat(self, name, desc):
        return self.add(("nat", name, desc), b"\x0c" + struct.pack(
            ">HH", self.utf8(name), self.utf8(desc)))

    def method(self, cls, name, desc):
        return self.add(("method", cls, name, desc), b"\x0a" + struct.pack(
            ">HH", self.cls(cls), self.nat(name, desc)))


def u2(v):
    return struct.pack(">H", v)


def class_file(name, methods):
    """A class extending Object with static methods given as (name,
    descriptor, max_stack, max_locals, code[, stack map]): code and the
    stack map are functions of the pool that return bytes, the stack map
    the body of a StackMapTable attribute (JVMS 4.7.4)."""
    p = Pool()
    this, sup, code_attr = p.cls(name), p.cls("java/lang/Object"), p.utf8("Code")
    body = b""
    for mname, desc, stack, locals_, code, *smt in methods:
        c = code(p)
        attrs = b""
        if smt:
            table = smt[0](p)
            attrs = u2(1) + u2(p.utf8("StackMapTable")) + struct.pack(
                ">I", len(table)) + table
        else:
            attrs = u2(0)
        attr = u2(stack) + u2(locals_) + struct.pack(">I", len(c)) + c + u2(0) + attrs
        body += u2(0x0008) + u2(p.utf8(mname)) + u2(p.utf8(desc)) + u2(1)
        body += u2(code_attr) + struct.pack(">I", len(attr)) + attr
    head = struct.pack(">IHH", 0xCAFEBABE, 0, 65) + u2(len(p.entries) + 1)
    head += b"".join(p.entries)
    head += u2(0x0020) + u2(this) + u2(sup) + u2(0) + u2(0) + u2(len(methods))
    return head + body + u2(0)


ALOAD_0, ILOAD_0, IRETURN, ARETURN, ICONST_1 = 0x2a, 0x1a, 0xac, 0xb0, 0x04
NEW, INVOKEVIRTUAL = 0xbb, 0xb6
ASTORE_1, ICONST_0, IFEQ, ILOAD_1 = 0x4c, 0x03, 0x99, 0x1b

CLASSES = {
    # An int becomes a reference and a reference an int: with both, a
    # program can point anywhere.
    "Forge": [
        ("addressOf", "(Ljava/lang/Object;)I", 1, 1,
         lambda p: bytes([ALOAD_0, IRETURN])),
        ("asFake", "(I)LFake;", 1, 1,
         lambda p: bytes([ILOAD_0, ARETURN])),
    ],
    # Returns an int it never pushed: the slot below its empty stack.
    "Peek": [
        ("below", "()I", 1, 0, lambda p: bytes([IRETURN])),
    ],
    # Calls a method on an Account whose constructor never ran.
    "Unborn": [
        ("balance", "()I", 1, 0, lambda p: bytes([NEW]) + u2(p.cls("Account"))
         + bytes([INVOKEVIRTUAL]) + u2(p.method("Account", "balance", "()I"))
         + bytes([IRETURN])),
    ],
    # Stores a reference in local 1 and, after a branch whose stack map
    # says local 1 is an int, reads it as one.
    "Mixup": [
        ("pick", "(Ljava/lang/Object;)I", 1, 2,
         lambda p: bytes([ALOAD_0, ASTORE_1, ICONST_0, IFEQ]) + u2(3)
         + bytes([ILOAD_1, IRETURN]),
         # One full_frame (255) at offset 6: locals Object, Integer (1).
         lambda p: u2(1) + bytes([255]) + u2(6) + u2(2) + bytes([7])
         + u2(p.cls("java/lang/Object")) + bytes([1]) + u2(0)),
    ],
    # Pushes 1 and keeps going, past the end of its code.
    "Falloff": [
        ("one", "()I", 1, 0, lambda p: bytes([ICONST_1])),
    ],
}

out = sys.argv[1]
for name, methods in CLASSES.items():
    with open(f"{out}/{name}.class", "wb") as f:
        f.write(class_file(name, methods))

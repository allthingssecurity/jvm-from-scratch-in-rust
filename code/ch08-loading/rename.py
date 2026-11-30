#!/usr/bin/env python3
"""Rename a class in a class file: replace the CONSTANT_Utf8 entry OLD by
NEW, which must have the same length so that no offset moves.
Usage: rename.py FILE OLD NEW"""
import sys

path, old, new = sys.argv[1], sys.argv[2].encode(), sys.argv[3].encode()
assert len(old) == len(new), "names must have the same length"
data = open(path, "rb").read()
# A Utf8 entry is tag 1, a big-endian u2 length, then the bytes.
entry = bytes([1, len(old) >> 8, len(old) & 0xFF]) + old
assert data.count(entry) == 1, "expected exactly one Utf8 entry " + sys.argv[2]
data = data.replace(entry, bytes([1, len(new) >> 8, len(new) & 0xFF]) + new)
open(path, "wb").write(data)

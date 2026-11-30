#!/usr/bin/env python3
"""Read the JDK's lib/modules (jimage) without the JDK.

Usage: jimage_read.py MODULES [RESOURCE [OUTFILE]]
  prints the header and statistics; with RESOURCE (e.g.
  /java.base/java/lang/Object.class) looks it up through the hash table
  and writes its bytes to OUTFILE.

Format (OpenJDK src/java.base/share/native/libjimage/imageFile.hpp):
  header, 7 x u4 in the file's byte order: magic 0xCAFEDADA,
  version (major << 16 | minor), flags, resource count, table length,
  locations size, strings size; then redirect[table length] (s4),
  offsets[table length] (u4), the locations bytes, the strings bytes.
  Resource bytes start right after that index.
"""
import struct
import sys
import zlib

MAGIC = 0xCAFEDADA
HASH_MULT = 0x01000193
KINDS = ["END", "MODULE", "PARENT", "BASE", "EXTENSION", "OFFSET",
         "COMPRESSED", "UNCOMPRESSED"]


def jhash(name, seed=HASH_MULT):
    # ImageStringsReader.hashCode: FNV-1 style over the UTF-8 bytes,
    # 32-bit signed arithmetic, then masked to 31 bits.
    for b in name.encode("utf-8"):
        seed = ((seed * HASH_MULT) ^ b) & 0xFFFFFFFF
    return seed & 0x7FFFFFFF


class JImage:
    def __init__(self, path):
        with open(path, "rb") as f:
            self.data = f.read()
        d = self.data
        magic_le = struct.unpack_from("<I", d, 0)[0]
        self.e = "<" if magic_le == MAGIC else ">"
        (self.magic, ver, self.flags, self.count, self.tlen, self.lsize,
         self.ssize) = struct.unpack_from(self.e + "7I", d, 0)
        if self.magic != MAGIC:
            raise ValueError("not a jimage: magic %#x" % self.magic)
        self.major, self.minor = ver >> 16, ver & 0xFFFF
        hdr = 28
        self.redirect = struct.unpack_from(
            self.e + "%di" % self.tlen, d, hdr)
        self.offsets = struct.unpack_from(
            self.e + "%dI" % self.tlen, d, hdr + 4 * self.tlen)
        self.loc_start = hdr + 8 * self.tlen
        self.str_start = self.loc_start + self.lsize
        self.index_size = self.str_start + self.ssize

    def string(self, off):
        s = self.str_start + off
        end = self.data.index(b"\0", s)
        return self.data[s:end].decode("utf-8")

    def location(self, i):
        # Attribute stream: byte = kind << 3 | (length - 1), then
        # `length` big-endian value bytes; kind 0 ends the stream.
        p = self.loc_start + self.offsets[i]
        attr = {}
        while True:
            b = self.data[p]
            kind, n = b >> 3, (b & 7) + 1
            if kind == 0:
                break
            attr[KINDS[kind]] = int.from_bytes(
                self.data[p + 1:p + 1 + n], "big")
            p += 1 + n
        return attr

    def name(self, attr):
        mod = self.string(attr.get("MODULE", 0))
        parent = self.string(attr.get("PARENT", 0))
        base = self.string(attr.get("BASE", 0))
        ext = self.string(attr.get("EXTENSION", 0))
        s = "/%s/" % mod if mod else ""
        s += parent + "/" if parent else ""
        s += base
        s += "." + ext if ext else ""
        return s

    def find(self, name):
        # BasicImageReader.getLocationIndex
        i = self.redirect[jhash(name) % self.tlen]
        if i < 0:
            i = -i - 1
        elif i > 0:
            i = jhash(name, i) % self.tlen
        else:
            return None
        attr = self.location(i)
        return attr if self.name(attr) == name else None

    def read(self, attr):
        start = self.index_size + attr.get("OFFSET", 0)
        csize = attr.get("COMPRESSED", 0)
        usize = attr.get("UNCOMPRESSED", 0)
        if csize == 0:
            return self.data[start:start + usize]
        # Compressed resource: 29-byte header (magic 0xCAFEFAFA, sizes,
        # decompressor name); only "zip" is handled here.
        raw = self.data[start:start + csize]
        e = self.e
        m, cs, us, dname, _cfg, _term = struct.unpack_from(
            e + "IQQIIB", raw, 0)
        assert m == 0xCAFEFAFA, hex(m)
        dn = self.string(dname)
        if dn != "zip":
            raise ValueError("decompressor %s not handled" % dn)
        return zlib.decompress(raw[29:29 + cs])


def main():
    img = JImage(sys.argv[1])
    print("file size        %d" % len(img.data))
    print("byte order       %s" % ("little" if img.e == "<" else "big"))
    print("magic            %#x" % img.magic)
    print("version          %d.%d" % (img.major, img.minor))
    print("flags            %d" % img.flags)
    print("resources        %d" % img.count)
    print("table length     %d" % img.tlen)
    print("locations size   %d" % img.lsize)
    print("strings size     %d" % img.ssize)
    print("index size       %d" % img.index_size)
    mods, compressed, base_classes, total = {}, 0, 0, 0
    for i in range(img.tlen):
        a = img.location(i)
        mod = img.string(a.get("MODULE", 0))
        mods[mod] = mods.get(mod, 0) + 1
        if a.get("COMPRESSED", 0):
            compressed += 1
        total += a.get("UNCOMPRESSED", 0)
        if mod == "java.base" and img.string(
                a.get("EXTENSION", 0)) == "class":
            base_classes += 1
    print("modules          %d (plus %d entries under /packages, "
          "/modules)" % (len([m for m in mods if m not in
                              ("packages", "modules", "")]),
                         mods.get("packages", 0) + mods.get("modules", 0)))
    print("compressed       %d of %d resources" % (compressed, img.tlen))
    print("java.base .class %d" % base_classes)
    print("bytes of content %d" % total)
    if len(sys.argv) > 2:
        attr = img.find(sys.argv[2])
        if attr is None:
            print("%s: not found" % sys.argv[2])
            sys.exit(1)
        body = img.read(attr)
        print("%s: %s" % (sys.argv[2], attr))
        print("first bytes      %s" % body[:8].hex(" "))
        if len(sys.argv) > 3:
            with open(sys.argv[3], "wb") as f:
                f.write(body)
            print("wrote %d bytes to %s" % (len(body), sys.argv[3]))


if __name__ == "__main__":
    main()

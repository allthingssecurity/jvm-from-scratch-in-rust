"""Where each part of a class file starts: walks the structure of
JVMS 4.1 and prints the offset and size of each part.
Usage: python3 -I layout.py Hello.class"""
import struct, sys

b = open(sys.argv[1], "rb").read()
pos = 0


def u(n):
    global pos
    v = int.from_bytes(b[pos:pos + n], "big")
    pos += n
    return v


def part(name, start):
    print(f"{start:5}  {pos - start:5}  {name}")


print("offset   size  part")
s = pos; u(4); part("magic", s)
s = pos; u(2); u(2); part("minor_version, major_version", s)
s = pos; count = u(2); part(f"constant_pool_count = {count}", s)
s = pos
SIZES = {3: 4, 4: 4, 5: 8, 6: 8, 7: 2, 8: 2, 9: 4, 10: 4, 11: 4, 12: 4,
         15: 3, 16: 2, 17: 4, 18: 4, 19: 2, 20: 2}
i = 1
while i < count:
    tag = u(1)
    if tag == 1:
        n = u(2)
        pos += n
    else:
        pos += SIZES[tag]
    i += 2 if tag in (5, 6) else 1
part(f"constant_pool[1..{count - 1}]", s)
s = pos; u(2); u(2); u(2); part("access_flags, this_class, super_class", s)
s = pos; n = u(2); pos += 2 * n; part(f"interfaces ({n})", s)


def attributes():
    for _ in range(u(2)):
        global pos
        u(2)
        n = u(4)
        pos += n


for what in ("fields", "methods"):
    s = pos
    n = u(2)
    for _ in range(n):
        u(2); u(2); u(2); attributes()
    part(f"{what} ({n})", s)
s = pos; attributes(); part("attributes", s)
print(f"{pos:5}         end of file ({len(b)} bytes)")

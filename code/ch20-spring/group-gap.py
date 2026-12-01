"""Group gap.sh's output by area, keeping the order in which HotSpot's
startup first bound each native. Usage: python3 group-gap.py GAPFILE"""
import sys

AREAS = [
    ("zip/inflate", ("java/util/zip/",)),
    ("NIO channels, sockets, epoll", ("sun/nio/ch/Net", "sun/nio/ch/IOUtil",
        "sun/nio/ch/EPoll", "sun/nio/ch/EventFD", "sun/nio/ch/Socket",
        "sun/nio/ch/NativeThread", "sun/nio/ch/UnixDispatcher")),
    ("file system", ("java/io/", "sun/nio/fs/", "sun/nio/ch/UnixFileDisp",
        "sun/nio/ch/FileDispatcherImpl")),
    ("net", ("java/net/", "jdk/net/")),
    ("threads", ("java/lang/Thread.", "java/lang/Object.wait",
        "java/lang/Object.notify", "jdk/internal/misc/Unsafe.park",
        "jdk/internal/misc/Unsafe.unpark")),
    ("misc", ("",)),
]

def area(native):
    native = native.split(" ")[0]
    for name, prefixes in AREAS:
        if any(native.startswith(p) for p in prefixes):
            return name

rows = [l.split(None, 1) for l in open(sys.argv[1])
        if l.startswith(("have ", "MISSING "))]
print(f"{len(rows)} natives bound by HotSpot in the logged runs, "
      f"{sum(r[0] == 'MISSING' for r in rows)} missing in cortado")
for name, _ in AREAS:
    mine = [(i, s, n.strip()) for i, (s, n) in enumerate(rows, 1)
            if area(n.strip()) == name]
    miss = [m for m in mine if m[1] == "MISSING"]
    print(f"\n== {name}: {len(mine)} bound, {len(miss)} missing "
          "(number = order of first binding)")
    for i, s, n in miss:
        sig, _, kind = n.partition(" ")
        tag = "" if kind == "linked" else "  [table: called or not]"
        print(f"  {i:3d} {sig}{tag}")

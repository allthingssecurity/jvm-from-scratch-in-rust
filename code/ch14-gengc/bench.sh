#!/bin/sh
# What the write barrier costs: cortado as chapter 13 left it (no
# barrier), cortado now, and cortado now with the card mark taken out of
# Heap::put_ref (built in ~/nobarrier), on Stores: 50 million reference
# stores and no allocation. hyperfine, one warm-up run and five measured.
# Usage (on the VM): ./bench.sh   (after ./compile.sh and ./baseline.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
CH13=$HOME/ch13/code/cortado/target/release/cortado
rm -rf ~/nobarrier && cp -r ../cortado ~/nobarrier
python3 - ~/nobarrier/vm/src/heap.rs <<'PY'
import sys
p = sys.argv[1]
s = open(p).read()
i = s.index("pub fn put_ref")
mark = "self.cards[r as usize >> CARD_SHIFT] = DIRTY;"
j = s.index(mark, i)
open(p, "w").write(s[:j] + "let _ = DIRTY;" + s[j + len(mark):])
PY
(cd ~/nobarrier && cargo build -q --release)
hyperfine -N --warmup 1 --runs 5 \
  -n "chapter 13" "$CH13 -cp out/tests Stores" \
  -n "chapter 14" "$CORTADO -cp out/tests Stores" \
  -n "chapter 14, no card mark" \
  "$HOME/nobarrier/target/release/cortado -cp out/tests Stores" 2>&1 |
  grep -E "Time|Range|Benchmark|±"

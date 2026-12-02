#!/bin/sh
# Chapter 21's counts, saved under results/raw/: the growth table over
# every snapshot (growth.sh), and cortado per crate and per module at the
# snapshots of chapters 18, 19 and 20. Reads git objects only:
# run it on your own machine, no VM needed.
# Usage: ./run.sh
cd "$(dirname "$0")" || exit 1
R=../../results/raw
./growth.sh "$R/ch21-growth.txt" > /dev/null
for ref in ch18 ch19 ch20; do
  python3 count.py "$ref" > "$R/ch21-count-$ref.txt"
done
sed -n "/^== growth/,/^$/p" "$R/ch21-growth.txt"

#!/bin/sh
# For each run that hit one.sh's time limit: how much of HotSpot's output
# it had printed, and whether all of that was the same. timeout's SIGTERM
# makes cortado run Shutdown.exit in a thread of its own, which stops on
# the file system provider (chapter 20's natives): that message and what
# follows it are not counted.
# Usage (on the VM): ./prefix.sh DIR
DIR=$1
grep TIMEOUT "$DIR/verdicts.txt" | while read -r c rest; do
  for f in "$DIR"/*/"$c.txt"; do
    grep -q '^exit status 124$' "$f" || continue
    sed -e '/^cortado: in thread/,$d' -e '/^exit status/d' "$f" > /tmp/prefix.co
    n=$(wc -l < /tmp/prefix.co)
    head -n "$n" "$DIR/hs/$c.txt" > /tmp/prefix.hs
    same=no; cmp -s /tmp/prefix.co /tmp/prefix.hs && same=yes
    all=$(($(wc -l < "$DIR/hs/$c.txt") - 1))
    m=$(basename "$(dirname "$f")")
    echo "$c $m: $n of $all lines in 120 s, the same as HotSpot's: $same"
  done
done

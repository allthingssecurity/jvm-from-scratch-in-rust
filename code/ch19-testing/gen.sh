#!/bin/sh
# Generate COUNT programs from seed FIRST with cgen into DIR/src and
# compile them into DIR/cls (javac -g, 250 files at a time; a batch that
# fails is compiled file by file, and a program javac refuses is a bug in
# cgen, listed in DIR/javac-failed.txt).
# Usage (on the VM): ./gen.sh FIRST COUNT DIR
set -e
cd "$(dirname "$0")"
FIRST=$1 COUNT=$2 DIR=$3
R=../cortado/target/release
rm -rf "$DIR/src" "$DIR/cls"
mkdir -p "$DIR/cls"
$R/cgen "$FIRST" "$COUNT" "$DIR/src"
: > "$DIR/javac-failed.txt"
ls "$DIR"/src/*.java | xargs -n 250 sh -c '
  javac -g -d "$0/cls" "$@" 2>/dev/null || for f in "$@"; do
    javac -g -d "$0/cls" "$f" 2>/dev/null || echo "$f" >> "$0/javac-failed.txt"
  done' "$DIR"
echo "generated $COUNT, javac refused $(wc -l < "$DIR/javac-failed.txt")"

#!/bin/sh
# cortado's growth, chapter by chapter: count.py on every snapshot tag.
# Reads git objects only (nothing is built or run): run it on any machine
# with git and Python 3, from anywhere in the repository.
# Usage: ./growth.sh [OUTFILE]   (default: print only)
#
# Each entry is NAME, or NAME=REF to count another ref under that name, or
# NAME=REF@BASE to also print the difference from BASE.
TAGS="ch02 ch03 ch04 ch05 ch06 ch07 ch08 ch09 ch10 ch11 ch12 ch13 ch14
ch15 ch16 ch17 ch18 ch19 ch20"
cd "$(dirname "$0")" || exit 1
# shellcheck disable=SC2086
if [ -n "$1" ]; then
  python3 count.py --growth $TAGS > "$1" && cat "$1"
else
  python3 count.py --growth $TAGS
fi

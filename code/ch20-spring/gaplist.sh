#!/bin/sh
# The gap list on this chapter's cortado: HotSpot's five logged runs
# (baseline.sh logs), then gap.sh; only what is missing, and the count.
# Usage (on the VM): ./gaplist.sh   (after ./build.sh)
cd "$(dirname "$0")"
./baseline.sh logs > /dev/null 2>&1
./gap.sh | grep -E '^(MISSING|gap:)'

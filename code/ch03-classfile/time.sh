#!/bin/sh
# Time javap -v -p and cjavap over the classes diff.sh extracted, three
# runs each, batches of 500 classes per process as in diff.sh.
# Usage (on the VM): ./time.sh   (after ./diff.sh)
set -e
cd "$(dirname "$0")"
CJAVAP=$(pwd)/../cortado/target/release/cjavap
W=/tmp/ch03-diff
cd $W/x/java.base
echo "classes: $(wc -l < $W/classes.txt)"
for run in 1 2 3; do
  for tool in javap $CJAVAP; do
    /usr/bin/time -f "$(basename $tool) run $run: %e s wall, %U s user, %M KB max RSS" \
      sh -c "xargs -n 500 $tool -v -p < $W/classes.txt > /dev/null"
  done
done

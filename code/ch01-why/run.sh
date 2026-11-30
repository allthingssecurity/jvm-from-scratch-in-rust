#!/bin/sh
# Everything chapter 1 measures, in the order the chapter shows it.
# Usage (on the VM): sh run.sh   (takes about a minute on an e2-standard-2)
set -e
D=~/code/ch01-why
for S in time phases cds classes natives beforemain jit; do
  echo "##### $S.sh"
  sh $D/$S.sh
done

#!/bin/sh
# Where Genesis spends its time with the CDS archive: JDK 21 maps the
# archive at a random address and relocates the pointers in it
# (ArchiveRelocationMode=1). Mode 0 maps it at the address it was built for.
# Usage (on the VM): sh cds.sh
set -e
. ~/code/ch01-why/compile.sh
cd $W
R="-XX:+UnlockDiagnosticVMOptions -XX:ArchiveRelocationMode"
for M in 1 0; do
  echo "=== ArchiveRelocationMode=$M: -Xlog:cds (lines about mapping)"
  java $GC $R=$M -Xlog:cds,cds+reloc=debug:file=$W/cds-$M.txt -Xlog:startuptime \
    -cp $W Hello | grep -E 'Genesis|Create VM'
  grep -i -E "relocation (start|done)|mapped static|alternative|heap +region|full module graph" $W/cds-$M.txt |
    cut -c1-110 | head -12
done
hyperfine -N --warmup 3 --runs 20 --style none --export-markdown $W/hf-cds.md \
  -n "ArchiveRelocationMode=1 (default)" "java $GC $R=1 -cp $W Hello" \
  -n "ArchiveRelocationMode=0" "java $GC $R=0 -cp $W Hello"
cat $W/hf-cds.md

#!/bin/sh
# How much of cortado's malloc memory is in use, and how much is free
# memory glibc keeps: after the first answer, gdb makes the running VM
# call malloc_stats() (to its stderr) and then malloc_trim(0), which
# returns free pages to the kernel; RSS before and after.
# Usage (on the VM): ./trim.sh [cortado flags...]
cd "$(dirname "$0")"
X=out/exploded/BOOT-INF
mkdir -p out/trim
../cortado/target/release/cortado "$@" -cp "$X/classes:$X/lib/*" \
  demo.HelloApp > out/trim/stdout.txt 2> out/trim/stderr.txt &
PID=$!
until curl -s -m 5 -o /dev/null localhost:8080/hello; do sleep 0.05; done
for i in 1 2 3 4 5 6 7 8 9 10; do curl -s -o /dev/null localhost:8080/hello; done
sleep 1
echo "rss after the first answer: $(ps -o rss= -p $PID | tr -d ' ') KB"
sudo gdb -q -p $PID -batch -ex 'call (void)malloc_stats()' \
  -ex 'call (int)malloc_trim(0)' > /dev/null 2>&1
sleep 1
echo "rss after malloc_trim(0):   $(ps -o rss= -p $PID | tr -d ' ') KB"
echo "== malloc_stats(), totals"
grep -A3 '^Total' out/trim/stderr.txt
echo "== the main arena (Arena 0)"
grep -A3 '^Arena 0' out/trim/stderr.txt
echo "arenas: $(grep -c '^Arena' out/trim/stderr.txt)"
kill -TERM $PID; wait $PID 2>/dev/null || true

#!/bin/sh
# The rest of the work HotSpot does around a main that does nothing:
# threads, JIT compilations, system calls, files, CPU time, one SIGSEGV.
# Usage (on the VM): sh beforemain.sh
set -e
. ~/code/ch01-why/compile.sh
cd $W
echo "=== threads of a JVM that sleeps in main (jcmd Thread.print)"
java $GC -cp $W Sleep & P=$!
sleep 1.5
jcmd $P Thread.print | grep '^"' | sed 's/ prio=.*//; s/ os_prio=.*//; s/ #[0-9]* \[[0-9]*\]//'
wait $P
echo "=== threads started by Empty (-Xlog:os+thread)"
java $GC -Xlog:os+thread:file=$W/thr.txt -cp $W Empty
echo "$(grep -c 'started (pthread' $W/thr.txt) started"
echo "=== methods compiled while Empty runs (-XX:+PrintCompilation)"
java $GC -XX:+PrintCompilation -cp $W Empty
echo "=== system calls of Empty (strace -f -c, top 10 by count)"
strace -f -c -S calls -o $W/sc.txt java $GC -cp $W Empty
head -12 $W/sc.txt; tail -1 $W/sc.txt
echo "=== files Empty opens successfully (strace -e openat)"
strace -f -e trace=openat -o $W/op.txt java $GC -cp $W Empty
grep 'openat(' $W/op.txt | grep -v ENOENT | sed 's/.*openat([^"]*"//; s/".*//' |
  sort -u > $W/files.txt
echo "$(wc -l < $W/files.txt) distinct files; those of the JDK:"
grep -E 'jvm|ch01' $W/files.txt
echo "=== SIGSEGVs during Empty (strace -e signal=SIGSEGV)"
strace -f -e trace=none -e signal=SIGSEGV -o $W/sig.txt java $GC -cp $W Empty
grep SIGSEGV $W/sig.txt | sed 's/^[0-9]* //'
echo "=== where it comes from (gdb)"
gdb -batch -ex 'handle SIGSEGV stop nopass' -ex run -ex 'x/2i $pc' \
  -ex 'info registers rsi' -ex 'bt 6' --args java $GC -cp $W Empty 2>&1 |
  grep -E 'received signal|=>|^ |^rsi|^#' | grep -v 'Python' || true
echo "=== CPU time against wall time (perf stat, 10 runs)"
sudo sysctl -q kernel.perf_event_paranoid=1
perf stat -r 10 -e task-clock,context-switches,page-faults \
  java $GC -cp $W Empty 2>&1 | grep -E 'task-clock|switches|faults|elapsed|user|sys'

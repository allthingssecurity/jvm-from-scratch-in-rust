#!/bin/sh
# Where the app's resident memory is, after its first answer: smaps.py
# over /proc/PID/smaps, and for HotSpot also its own account (Native
# Memory Tracking). The same exploded class path as check-run.sh.
# Usage (on the VM): ./rss.sh cortado|java [VM flags...]
#   ENV="MALLOC_ARENA_MAX=1" runs the JVM with that environment
cd "$(dirname "$0")"
KIND=$1; shift
X=out/exploded/BOOT-INF
mkdir -p out/rss
case $KIND in
  cortado) CMD="../cortado/target/release/cortado"
    CP="$X/classes:$X/lib/*" ;;
  java) CMD="java -XX:+UseSerialGC -XX:NativeMemoryTracking=summary"
    CP=$X/classes; for j in $X/lib/*.jar; do CP=$CP:$j; done ;;
esac
echo "command: ${ENV:-}$KIND $*"
env ${ENV:-} $CMD "$@" -cp "$CP" demo.HelloApp > out/rss/stdout.txt 2>&1 &
PID=$!
n=0
until curl -s -m 5 -o /dev/null localhost:8080/hello || [ $n -gt 3000 ]; do
  sleep 0.05; n=$((n + 1))
done
for i in 1 2 3 4 5 6 7 8 9 10; do curl -s -o /dev/null localhost:8080/hello; done
sleep 1
echo "threads: $(ls /proc/$PID/task | wc -l), rss: $(ps -o rss= -p $PID) KB"
# sudo: reading another process's /proc/PID/task/*/syscall (where each
# thread's stack pointer is) needs ptrace rights.
sudo python3 smaps.py $PID $((200 << 20))
if [ $KIND = java ]; then
  jcmd $PID VM.native_memory summary | grep -E '^-|committed=' |
    grep -E '^Total|^-' | sed 's/^ *//' | cut -c1-90
fi
kill -TERM $PID; wait $PID 2>/dev/null || true

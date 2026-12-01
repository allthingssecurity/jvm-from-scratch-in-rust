#!/bin/sh
# Start the app once on HotSpot, wait until GET /hello answers, and
# print the time to the first answer, Spring's own startup line and the
# RSS; then stop it.
# Usage (on the VM): ./hs-run.sh fat|exploded [java flags...]
#   LOGDIR=dir also writes -Xlog:class+load, -Xlog:jni+resolve and
#   -verbose:jni to dir, the natives bound before and after the first
#   request apart, and jcmd Thread.print at steady state.
set -e
cd "$(dirname "$0")"
KIND=$1; shift
X=out/exploded
case $KIND in
  fat) MAIN="-jar app/target/hello.jar" ;;
  exploded) CP=$X/BOOT-INF/classes
    for j in $X/BOOT-INF/lib/*.jar; do CP=$CP:$j; done
    MAIN="-cp $CP demo.HelloApp" ;;
  *) echo "fat or exploded"; exit 2 ;;
esac
LOG=$(mktemp)
if [ -n "$LOGDIR" ]; then
  mkdir -p "$LOGDIR"
  set -- "$@" -Xlog:class+load:file="$LOGDIR"/class-load.txt:uptime \
    -Xlog:jni+resolve=debug:file="$LOGDIR"/jni-resolve.txt:uptime \
    -verbose:jni
fi
while curl -s -o /dev/null localhost:8080/hello; do sleep 0.2; done
T0=$(date +%s%N)
java -XX:+UseSerialGC "$@" $MAIN >"$LOG" 2>&1 &
PID=$!
until curl -s -o /dev/null localhost:8080/hello; do
  kill -0 $PID 2>/dev/null || { cat "$LOG"; exit 1; }
  sleep 0.01
done
T1=$(date +%s%N)
echo "first answer after $(( (T1 - T0) / 1000000 )) ms"
grep -o 'Started HelloApp in .*' "$LOG" | sed 's/^/spring: /'
echo "answer: $(curl -s localhost:8080/hello)"
echo "rss after first request: $(ps -o rss= -p $PID) KB"
if [ -n "$LOGDIR" ]; then
  cp "$LOGDIR"/jni-resolve.txt "$LOGDIR"/jni-resolve-startup.txt
  sleep 2
  jcmd $PID Thread.print >"$LOGDIR"/threads.txt
  grep -c '^"' "$LOGDIR"/threads.txt | sed 's/^/threads (jcmd): /'
  grep -c 'Dynamic-linking\|Registering' "$LOGDIR"/jni-resolve-startup.txt |
    sed 's/^/jni lines before the first request: /'
  cp "$LOG" "$LOGDIR"/stdout.txt
fi
if [ -n "$LOAD" ]; then
  # Warm up, then measure: wrk and the server share the VM's 2 vCPUs.
  wrk -t1 -c8 -d"${WARM:-10}"s http://localhost:8080/hello >/dev/null
  for i in 1 2 3; do
    wrk -t1 -c8 -d"${DUR:-10}"s http://localhost:8080/hello |
      grep -E 'Requests/sec|Latency' | tr -s ' ' | sed "s/^/wrk run $i:/"
  done
  ab -q -n "${ABN:-20000}" -c 8 http://localhost:8080/hello |
    grep -E 'Requests per second|Failed requests' | tr -s ' ' |
    sed 's/^/ab: /'
  echo "rss after load: $(ps -o rss= -p $PID) KB"
fi
kill $PID; wait $PID 2>/dev/null || true
rm -f "$LOG"

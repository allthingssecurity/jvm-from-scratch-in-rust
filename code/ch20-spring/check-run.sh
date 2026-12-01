#!/bin/sh
# One run of the Spring Boot app on the exploded class path (or, with
# FAT=1, as the fat jar with -jar), cortado or HotSpot: start it, poll
# GET /hello every 10 ms, print the time to the first answer, Spring's
# own startup line, a few answers, RSS; a short wrk run; then SIGTERM,
# and how the process ended.
# Usage (on the VM): ./check-run.sh cortado|java [VM flags...]
#   LIMIT=s   give up on the first answer after s seconds (default 300)
#   WRK="-t2 -c10 -d10s"   wrk's arguments; WRK=none skips the load
#   OUT=dir   keep the app's stdout and stderr there (default out/check)
#   FAT=1     java -jar app/target/hello.jar instead
#   LOG=1     print the app's log from "Starting" to "Started"
cd "$(dirname "$0")"
KIND=$1; shift
X=out/exploded/BOOT-INF
OUT=${OUT:-out/check}
mkdir -p "$OUT"
case $KIND in
  cortado) CMD="../cortado/target/release/cortado"
    CP="$X/classes:$X/lib/*" ;;
  java) CMD="java -XX:+UseSerialGC"
    CP=$X/classes; for j in $X/lib/*.jar; do CP=$CP:$j; done ;;
  *) echo "cortado or java"; exit 2 ;;
esac
if curl -s -m 2 -o /dev/null localhost:8080/hello; then
  echo "port 8080 is busy"; exit 1
fi
if [ "${FAT:-}" = 1 ]; then set -- "$@" -jar app/target/hello.jar
else set -- "$@" -cp "$CP" demo.HelloApp; fi
echo "command: $KIND $*" | sed 's/-cp [^ ]* /-cp ... /'
T0=$(date +%s%N)
$CMD "$@" >"$OUT/stdout.txt" 2>"$OUT/stderr.txt" &
PID=$!
ok=0
while [ $(( ($(date +%s%N) - T0) / 1000000000 )) -lt "${LIMIT:-300}" ]; do
  if curl -s -m 5 -o /dev/null localhost:8080/hello; then ok=1; break; fi
  kill -0 $PID 2>/dev/null || break
  sleep 0.01
done
T1=$(date +%s%N)
if [ $ok = 0 ]; then
  echo "no answer after $(( (T1 - T0) / 1000000 )) ms"
  kill -0 $PID 2>/dev/null && echo "process still running" ||
    { wait $PID; echo "process exited with status $?"; }
  echo "== last lines of stdout"; tail -15 "$OUT/stdout.txt" | cut -c1-220
  echo "== last lines of stderr"; tail -25 "$OUT/stderr.txt" | cut -c1-220
  kill -9 $PID 2>/dev/null
  exit 1
fi
echo "first answer after $(( (T1 - T0) / 1000000 )) ms"
echo "rss after first answer: $(ps -o rss= -p $PID | tr -d ' ') KB"
for i in 1 2 3 4 5; do
  S=$(date +%s%N)
  A=$(curl -s -m 10 -w ' [HTTP %{http_code}]' localhost:8080/hello)
  echo "curl $i: $(echo "$A" | tr -d '\n') in $(( ($(date +%s%N) - S) / 1000000 )) ms"
done
grep -o 'Started HelloApp in .*' "$OUT/stdout.txt" | sed 's/^/spring: /'
if [ "${WRK:-}" != none ]; then
  echo "== wrk ${WRK:--t2 -c10 -d10s} http://localhost:8080/hello"
  wrk ${WRK:--t2 -c10 -d10s} http://localhost:8080/hello
  echo "rss after wrk: $(ps -o rss= -p $PID | tr -d ' ') KB"
  echo "curl after wrk: $(curl -s -m 10 localhost:8080/hello)"
fi
echo "== SIGTERM"
S=$(date +%s%N)
kill -TERM $PID
n=0
while kill -0 $PID 2>/dev/null && [ $n -lt 3000 ]; do sleep 0.01; n=$((n+1)); done
if kill -0 $PID 2>/dev/null; then
  echo "still running 30 s after SIGTERM; threads:"
  ls /proc/$PID/task | wc -l
  kill -9 $PID; wait $PID 2>/dev/null
  echo "killed with SIGKILL"
else
  wait $PID; st=$?
  echo "exited with status $st, $(( ($(date +%s%N) - S) / 1000000 )) ms after SIGTERM"
fi
if [ "${LOG:-}" = 1 ]; then
  echo "== the app's log, from Starting to Started: time and message"
  # date, level, pid, thread and logger off: the time and the message
  re='s/^[0-9-]+T([0-9:.]+)Z +[A-Z]+ +[0-9]+ --- \[[^]]*\] [^ ]+ +: /\1 /'
  sed -n '/Starting HelloApp/,/Started HelloApp/p' "$OUT/stdout.txt" |
    sed -E "$re" | cut -c1-110
fi
echo "== the app's last lines"
tail -6 "$OUT/stdout.txt" | cut -c1-220
echo "== stderr (last lines)"
grep -v '^\[' "$OUT/stderr.txt" | tail -10 | cut -c1-220

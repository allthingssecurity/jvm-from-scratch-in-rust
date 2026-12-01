#!/bin/sh
# One measured run of the Spring Boot app: start it, poll GET /hello
# every 10 ms until it answers, then wrk: a warm-up, then measured runs,
# all in the same process; RSS after the first answer and after the
# load; then SIGTERM. Prints one line.
# Usage (on the VM): ./one.sh LABEL cortado|java [VM flags...]
#   FAT=1        java -jar app/target/hello.jar instead of the exploded
#                class path
#   WARM=10s     wrk's warm-up; WARM=none skips the load entirely
#   RUNS=3       measured wrk runs of DUR (10s) each, wrk -t2 -c10
cd "$(dirname "$0")"
LABEL=$1 KIND=$2; shift 2
X=out/exploded/BOOT-INF
mkdir -p out/one
case $KIND in
  cortado) CMD=../cortado/target/release/cortado
    CP="$X/classes:$X/lib/*" ;;
  java) CMD="java -XX:+UseSerialGC"
    CP=$X/classes; for j in $X/lib/*.jar; do CP=$CP:$j; done ;;
esac
if [ "${FAT:-}" = 1 ]; then set -- "$@" -jar app/target/hello.jar
else set -- "$@" -cp "$CP" demo.HelloApp; fi
while curl -s -m 1 -o /dev/null localhost:8080/hello; do sleep 1; done
T0=$(date +%s%N)
$CMD "$@" > out/one/stdout.txt 2> out/one/stderr.txt &
PID=$!
ok=0
while [ $(( ($(date +%s%N) - T0) / 1000000000 )) -lt 300 ]; do
  if curl -s -m 5 -o /dev/null localhost:8080/hello; then ok=1; break; fi
  kill -0 $PID 2>/dev/null || break
  sleep 0.01
done
MS=$(( ($(date +%s%N) - T0) / 1000000 ))
if [ $ok = 0 ]; then
  echo "$LABEL: no answer after $MS ms"; kill -9 $PID; exit 1
fi
RSS1=$(ps -o rss= -p $PID | tr -d ' ')
sleep 1
SPRING=$(grep -o 'Started HelloApp in [0-9.]* seconds (process running for [0-9.]*' \
  out/one/stdout.txt | sed 's/Started HelloApp in \([0-9.]*\) seconds (process running for \([0-9.]*\)/\1 s (process \2 s)/')
RPS=""
if [ "${WARM:-10s}" != none ]; then
  wrk -t2 -c10 -d${WARM:-10s} http://localhost:8080/hello > /dev/null
  i=0
  while [ $i -lt ${RUNS:-3} ]; do
    r=$(wrk -t2 -c10 -d${DUR:-10s} http://localhost:8080/hello |
      awk '/Requests\/sec/ {print $2}')
    RPS="$RPS $r"; i=$((i + 1))
  done
fi
RSS2=$(ps -o rss= -p $PID | tr -d ' ')
kill -TERM $PID; wait $PID; ST=$?
echo "$LABEL: first answer $MS ms, spring $SPRING, rss $RSS1 KB," \
  "req/s$RPS, rss after $RSS2 KB, exit $ST"

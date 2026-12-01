#!/bin/sh
# Classes loaded by the time of the first answer: HotSpot's
# -Xlog:class+load and cortado's -Xtrace:class+load, counted the moment
# GET /hello first answers; then where they came from.
# Usage (on the VM): ./classes.sh cortado|java [VM flags...]
#   FAT=1 for the fat jar
cd "$(dirname "$0")"
KIND=$1; shift
X=out/exploded/BOOT-INF
mkdir -p out/classes
LOG=out/classes/$KIND.log
rm -f $LOG
case $KIND in
  cortado) CMD="../cortado/target/release/cortado -Xtrace:class+load"
    CP="$X/classes:$X/lib/*" ;;
  java) CMD="java -XX:+UseSerialGC -Xlog:class+load:file=$LOG"
    CP=$X/classes; for j in $X/lib/*.jar; do CP=$CP:$j; done ;;
esac
if [ "${FAT:-}" = 1 ]; then set -- "$@" -jar app/target/hello.jar
else set -- "$@" -cp "$CP" demo.HelloApp; fi
if [ $KIND = cortado ]; then
  $CMD "$@" > out/classes/stdout.txt 2> $LOG &
else
  $CMD "$@" > out/classes/stdout.txt 2>&1 &
fi
PID=$!
until curl -s -m 5 -o /dev/null localhost:8080/hello; do sleep 0.01; done
cp $LOG $LOG.first
kill -TERM $PID; wait $PID
L=$LOG.first
echo "$KIND $*" | sed 's/-cp [^ ]* /-cp ... /'
echo "classes loaded by the first answer: $(grep -c 'source:' $L)"
echo "  from lib/modules (jrt:/):       $(grep -c 'source: jrt:/' $L)"
echo "  from the CDS archive:           $(grep -c 'source: shared objects file' $L)"
echo "  from jars (file: .jar):         $(grep -c 'source: file:.*\.jar' $L)"
echo "  from nested jars (jar:nested:): $(grep -c 'source: jar:nested' $L)"
echo "  from BOOT-INF/classes:          $(grep -c 'source: file:.*BOOT-INF/classes' $L)"
echo "  lambdas, proxies, CGLIB, other: $(grep 'source:' $L | grep -v -c -E 'source: (jrt:/|shared objects file|file:|jar:nested)')"

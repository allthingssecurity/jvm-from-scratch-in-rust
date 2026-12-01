#!/bin/sh
# Run the test programs on HotSpot's interpreter (Serial collector) and
# on cortado; compare what they print and how they exit. The socket
# programs run as servers with Python clients, or as a client of
# Python's http.server.
# Usage (on the VM): ./compare.sh [Name ...]   (after ./compile.sh)
#   FLAGS="-Xjit:threshold=0,sync" adds cortado flags (chapter 20: with
#   every method compiled).
cd "$(dirname "$0")"
CORTADO="../cortado/target/release/cortado ${FLAGS:-}"
JAVA="java -Xint -XX:+UseSerialGC"
JAR=$(ls out/exploded/BOOT-INF/lib/spring-core-*.jar)
[ $# -gt 0 ] || set -- Hello ZipRead Files EchoServer SelectEcho HttpGet \
  SystemInfo Walk StreamIter ArrayReflect Nested Params Loaders
port=9400

# run NAME OUT JVM...: one program on one JVM, its output in OUT. Both
# JVMs get the same port: the server sockets set SO_REUSEADDR.
run() {
  name=$1 out=$2; shift 2
  rm -f $out $out.server
  case $name in
    Hello) "$@" -cp out/hello.jar Hello > $out 2>&1 ;;
    ZipRead) "$@" -cp out/tests ZipRead $JAR > $out 2>&1 ;;
    Files) "$@" -cp out/tests Files java/tests > $out 2>&1 ;;
    Loaders) "$@" -cp out/tests Loaders out/plugin > $out 2>&1 ;;
    Walk|StreamIter|ArrayReflect|Nested|Params)
      "$@" -cp out/tests $name > $out 2>&1 ;;
    # The pid is the shell's own: exec makes the JVM that process.
    SystemInfo) sh -c 'exec "$@" -cp out/tests SystemInfo $$' sh "$@" \
      > $out 2>&1 ;;
    EchoServer|SelectEcho)
      "$@" -cp out/tests $name $port 3 > $out.server 2>&1 &
      pid=$!
      i=0
      until grep -q listening $out.server || [ $i -gt 300 ]; do
        sleep 0.1; i=$((i + 1))
      done
      for w in one two three; do
        python3 client.py $port $w >> $out 2>&1
      done
      wait $pid; echo "exit status $?" >> $out
      cat $out.server >> $out ;;
    HttpGet)
      python3 -m http.server $port --bind 127.0.0.1 -d java/tests \
        > /dev/null 2>&1 &
      pid=$!
      sleep 1
      "$@" -cp out/tests HttpGet $port /Hello.java > $out 2>&1
      kill $pid ;;
  esac
}

same=0 differ=0
for c in "$@"; do
  port=$((port + 1))
  run $c out/$c.hotspot $JAVA; hs=$?
  run $c out/$c.cortado $CORTADO; co=$?
  lines="$(wc -l < out/$c.cortado) lines, exit status $co"
  if cmp -s out/$c.hotspot out/$c.cortado && [ $hs = $co ]; then
    echo "same      $c: $lines"
    same=$((same + 1))
  else
    echo "DIFFERENT $c: exit status $hs (HotSpot) and $co (cortado)"
    diff out/$c.hotspot out/$c.cortado | head -${DIFFLINES:-12}
    differ=$((differ + 1))
  fi
done
echo "same: $same, different: $differ"

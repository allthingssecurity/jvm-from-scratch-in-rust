#!/bin/sh
# Signals to a waiting program (Hup.java) on both JVMs. kill -HUP: the
# program's Java handler runs, then main returns and the shutdown hook
# runs. The same with HUP ignored, as nohup leaves it: neither JVM
# installs the handler. kill -TERM: the JDK's own handler calls
# Runtime.exit(143).
# Usage (on the VM): ./signals.sh   (after ./compile.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
for how in HUP nohup TERM; do
  sig=$how
  [ $how = nohup ] && sig=HUP
  for jvm in "java -Xint -XX:+UseSerialGC" "$CORTADO"; do
    note=""
    [ $how = nohup ] && note=", HUP ignored"
    echo "== kill -$sig, ${jvm%% *}$note"
    # env sets SIGHUP for the JVM either way: a script run under nohup
    # (as long runs are) inherits it ignored, and sh cannot reset that.
    if [ $how = nohup ]; then
      env --ignore-signal=HUP $jvm -cp out/tests Hup > out/hup.txt 2>&1 &
    else
      env --default-signal=HUP $jvm -cp out/tests Hup > out/hup.txt 2>&1 &
    fi
    pid=$!
    sleep 2
    kill -$sig $pid
    wait $pid
    echo "exit status $?"
    head -4 out/hup.txt
  done
done

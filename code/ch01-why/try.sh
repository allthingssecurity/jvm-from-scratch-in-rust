#!/bin/bash
# The commands chapter 1 invites you to type on your own machine, run the
# way you would type them: in a fresh folder holding only the six programs,
# with nothing but a JDK 21 and a POSIX shell (bash, for its time keyword).
# Usage (on the VM): bash try.sh [setup|time|startup|cds|classes|natives|
#                                 threads|indy|jit|all]
set -e
T=/tmp/ch01-try
rm -rf $T; mkdir -p $T; cp ~/code/ch01-why/java/*.java $T; cd $T
javac *.java
# Print each command as the reader types it, then run it.
run() { echo "\$ $*"; eval "$*"; }
G=-XX:+UseSerialGC
S=${1:-all}
has() { [ "$S" = all ] || [ "$S" = "$1" ]; }

if has setup; then
  echo "=== setup"
  rm -f *.class
  run 'java -version'
  run 'javac *.java'
  run 'ls *.class'
fi
if has time; then
  echo "=== time"
  run "time java $G Hello"
  run "time java $G -Xshare:off Hello"
  run "time java $G -Xint Hello"
  run "hyperfine -N --warmup 3 'java $G Hello' 'java $G -Xshare:off Hello'"
fi
if has startup; then
  echo "=== startup"
  run "java $G -Xshare:off -Xlog:startuptime Hello"
  run "java $G -Xlog:startuptime Hello"
fi
if has cds; then
  echo "=== cds"
  run "java $G -Xlog:cds,cds+reloc=debug:file=cds.txt Hello"
  run 'grep -E "Mapped static|archive relocation|heap +region|module graph"'\
' cds.txt'
  # Typed on three lines, as the book shows it.
  run "java $G -XX:+UnlockDiagnosticVMOptions \\
  -XX:ArchiveRelocationMode=0 -Xlog:startuptime Hello |
  grep -E \"Genesis|Create VM\""
fi
if has classes; then
  echo "=== classes"
  run "java $G -Xlog:class+load:file=load.txt Hello"
  run 'wc -l load.txt'
  run 'grep -c "shared objects file" load.txt'
  run "java $G -Xshare:off -Xlog:class+load:file=load-off.txt Hello"
  run 'wc -l load-off.txt'
  run 'head -3 load-off.txt'
  run "java $G -Xshare:off -Xlog:class+init=info:file=init.txt Hello"
  run 'grep -c Initializing init.txt'
fi
if has natives; then
  echo "=== natives"
  run "java $G -Xshare:off -Xlog:jni+resolve=debug:file=jni.txt Hello"
  run 'grep -c "Registering JNI" jni.txt'
  run 'grep -c Dynamic-linking jni.txt'
  run 'grep Dynamic-linking jni.txt'
fi
if has threads; then
  echo "=== threads"
  run "java $G Sleep &"
  sleep 1.5
  run "jcmd Sleep Thread.print | grep '^\"'"
  wait
  run "java $G -XX:+PrintCompilation Empty"
fi
if has indy; then
  echo "=== indy"
  run 'javap -c Concat Lambda | grep invokedynamic'
  run "java $G -Xshare:off -Xlog:class+load:file=concat.txt Concat"
  run 'wc -l concat.txt'
  run "java $G -Xshare:off -Xlog:class+load:file=lambda.txt Lambda"
  run 'wc -l lambda.txt'
fi
if has jit; then
  echo "=== jit"
  run "java $G -XX:+PrintCompilation Hot 20000"
  run 'javap -c Hot'
  run "time java $G -Xint Hot 20000"
  run "time java $G Hot 20000"
fi

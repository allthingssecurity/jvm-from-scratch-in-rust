#!/bin/sh
# The HotSpot baseline for chapter 20, in four parts.
# Usage (on the VM): ./baseline.sh app|logs|startup|load
set -e
cd "$(dirname "$0")"
case $1 in
app)
  java -version 2>&1; mvn -v 2>&1 | head -1 | sed 's/\x1b\[[0-9;]*m//g'
  tr -d '\r' < out/exploded/META-INF/MANIFEST.MF |
    grep -E 'Spring-Boot-Version|Main-Class|Start-Class'
  ls -l app/target/hello.jar | awk '{print $5 " bytes  hello.jar"}'
  ls out/exploded/BOOT-INF/lib
  find out/exploded/BOOT-INF/classes -name '*.class' | wc -l |
    sed 's/$/ class files of our own/'
  for j in out/exploded/BOOT-INF/lib/*.jar; do jar tf "$j"; done |
    grep -c '\.class$' | sed 's/$/ class files in the 30 jars/'
  ;;
logs)
  # -Xshare:off: every JDK class comes from lib/modules, as on cortado.
  for kind in fat exploded; do
    for jit in default xint; do
      F=; [ $jit = xint ] && F=-Xint
      echo "== $kind, $jit, -Xshare:off, with the logs"
      LOGDIR=out/logs-$kind-$jit ./hs-run.sh $kind -Xshare:off $F
    done
  done
  echo "== exploded, -XX:-UseCRC32Intrinsics (so CRC32 shows its natives)"
  LOGDIR=out/logs-exploded-nocrc ./hs-run.sh exploded -Xshare:off \
    -XX:+UnlockDiagnosticVMOptions -XX:-UseCRC32Intrinsics \
    -XX:-UseAdler32Intrinsics
  ;;
startup)
  for kind in fat exploded; do
    for share in on off; do
      for jit in default -Xint -XX:TieredStopAtLevel=1; do
        F=; [ $jit != default ] && F=$jit
        for i in 1 2 3; do
          printf '%s -Xshare:%s %s run %s: ' $kind $share $jit $i
          ./hs-run.sh $kind -Xshare:$share $F |
            sed -n -e 's/first answer after //p' \
              -e 's/spring: Started HelloApp in / spring /p' |
            tr '\n' ' '
          echo
        done
      done
    done
  done
  ;;
load)
  for kind in exploded fat; do
    for jit in default -XX:TieredStopAtLevel=1 -Xint; do
      F=; [ $jit != default ] && F=$jit
      echo "== $kind $jit (CDS on)"
      if [ $jit = -Xint ]; then
        LOAD=1 WARM=10 DUR=10 ABN=3000 ./hs-run.sh $kind $F
      else
        LOAD=1 ./hs-run.sh $kind $F
      fi
    done
  done
  ;;
*) echo "app, logs, startup or load"; exit 2 ;;
esac

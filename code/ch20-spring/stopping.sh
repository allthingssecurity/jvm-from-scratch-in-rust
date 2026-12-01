#!/bin/sh
# What the fat jar loads while it stops: cortado -Xjit with
# -Xtrace:class+load, started and stopped by check-run.sh (SIGTERM), then
# the classes Tomcat's web application loader defines on the way out.
# Usage (on the VM): ./stopping.sh
cd "$(dirname "$0")"
OUT=out/stopping FAT=1 WRK=none ./check-run.sh cortado -Xjit -Xmx256m \
  -Xtrace:class+load | grep -E 'first answer|exited'
grep -E 'JdbcLeakPrevention' out/stopping/stderr.txt | cut -c1-160

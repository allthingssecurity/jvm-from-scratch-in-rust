#!/bin/sh
# Chapter 15: Java threads as OS threads in cortado: monitors, wait and
# notify, park, the JDK's own threads, safepoints, and the memory model.
# Run it on an e2-standard-2: two vCPUs, so two threads run at once.
# Usage (on the VM): ./run.sh   (after ./build.sh)
cd "$(dirname "$0")"
CORTADO=../cortado/target/release/cortado
./compile.sh || exit 1
echo "== Counter: two threads, a lock and a race"
$CORTADO -Xtrace:threads -cp out/tests Counter
echo "== the JDK's own threads"
$CORTADO -Xtrace:threads -cp out/tests Hello
echo "== SleepGc: a thread sleeps while another collects"
$CORTADO -Xms16m -Xmx16m -Xtrace:gc,safepoint -cp out/tests SleepGc 2>&1 |
  sed -n '1,4p;$p'
echo "== this chapter's programs on both"
./compare.sh
echo "== what Pools and Clean printed on cortado"
cat out/Pools.cortado out/Clean.cortado
echo "== SystemThreads on HotSpot"
cat out/SystemThreads.hotspot
echo "== the classes of Hello"
./classes.sh
echo "== signals and the Signal Dispatcher"
./signals.sh
echo "== what the stores compile to"
./fences.sh
echo "== store buffering"
./jmm.sh
echo "== earlier chapters' programs, compared"
./earlier.sh
echo "== and under -Xgc:stress,verify"
./stress.sh

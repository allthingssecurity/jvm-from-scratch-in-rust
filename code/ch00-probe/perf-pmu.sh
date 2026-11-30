#!/bin/sh
# Does this VM expose hardware performance counters to perf?
# Usage (on the VM): sh perf-pmu.sh
echo "perf_event_paranoid=$(cat /proc/sys/kernel/perf_event_paranoid)"
lscpu | grep -E 'Model name|Hypervisor'
sudo dmesg | grep -iE 'Performance Events|PMU' | head -5
ls /sys/bus/event_source/devices/
echo "--- perf stat as a normal user"
perf stat -e cycles,instructions true 2>&1 | grep -E 'cycles|instructions|not supported|denied|paranoid' | head -4
echo "--- sudo perf stat (2 s of a busy loop)"
sudo perf stat -e cycles,instructions,branches,branch-misses,cache-misses,task-clock \
  timeout 2 sh -c 'while :; do :; done' 2>&1 | grep -vE '^$|Performance counter'

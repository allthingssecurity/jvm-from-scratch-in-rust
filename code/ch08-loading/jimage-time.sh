#!/bin/sh
# How long listing lib/modules takes: cjimage list against the JDK's
# jimage list, a Java program. hyperfine, one warm-up run and ten
# measured. Run on an e2-standard-2.
# Usage (on the VM): ./jimage-time.sh   (after ./build.sh)
cd "$(dirname "$0")"
R=../cortado/target/release
J=/usr/lib/jvm/java-21-openjdk-amd64
hyperfine -N --warmup 1 --runs 10 "$R/cjimage list $J/lib/modules" \
  "jimage list $J/lib/modules" 2>&1 | grep -v '^ *$'

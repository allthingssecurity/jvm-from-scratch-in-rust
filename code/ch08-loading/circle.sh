#!/bin/sh
# Chapter 7's cortado on the class circle that compile.sh makes (CircleA
# extends CircleB extends CircleA). Nothing in it remembers which classes
# are being loaded, so it recurses until Rust's stack runs out. It runs
# the copy of git tag ch07 that code/lab/push-tag.sh puts in ~/ch07,
# built here first.
# Usage (on the VM): ./circle.sh   (after ./compile.sh, and
#   ./push-tag.sh VM ch07 in code/lab/ on your machine)
cd "$(dirname "$0")"
(cd ~/ch07/code/cortado && cargo build --release -q) || exit 1
echo "chapter 7 snapshot (git tag ch07):" \
  "cortado -cp out/circle:out/standin Circle"
~/ch07/code/cortado/target/release/cortado -cp out/circle:out/standin \
  Circle 2>&1
echo "exit status $?"

#!/bin/sh
# Install swap, Ubuntu's Rust toolchain, OpenJDK 21, the JVM lab tools and
# hsdis (for HotSpot's -XX:+PrintAssembly) on a lab VM.
# Usage: ./setup-vm.sh NAME
cd "$(dirname "$0")"
NAME=${1:?usage: setup-vm.sh NAME}
# A VM that free-vm.sh has just created needs half a minute before SSH works.
./wait.sh "$NAME" &&
  ./copy-to.sh "$NAME" inside-vm-setup.sh inside-hsdis-setup.sh &&
  ./on.sh "$NAME" 'sh inside-vm-setup.sh && sh inside-hsdis-setup.sh'

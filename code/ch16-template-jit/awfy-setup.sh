#!/bin/sh
# Are We Fast Yet (github.com/smarr/are-we-fast-yet, MIT and BSD, see its
# LICENSE.md): clone it into ~/are-we-fast-yet and compile its Java
# benchmarks into ~/awfy. Its sources stay out of this book's repository.
# Usage (on the VM): ./awfy-setup.sh
set -e
cd ~
[ -d are-we-fast-yet ] || git clone -q https://github.com/smarr/are-we-fast-yet.git
cd are-we-fast-yet
echo "are-we-fast-yet commit $(git log -1 --format='%h %cs')"
rm -rf ~/awfy && mkdir -p ~/awfy
javac -d ~/awfy benchmarks/Java/src/*.java benchmarks/Java/src/*/*.java

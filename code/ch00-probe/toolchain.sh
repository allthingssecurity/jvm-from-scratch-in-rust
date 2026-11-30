#!/bin/sh
# Versions and packages of the lab toolchain (chapter 2).
# Usage (on the VM): sh toolchain.sh
J=/usr/lib/jvm/java-21-openjdk-amd64
. /etc/os-release; echo "$PRETTY_NAME, kernel $(uname -r), $(nproc) vCPU, \
$(free -m | awk '/Mem:/{print $2}') MB RAM"
lscpu | grep 'Model name'
for f in avx2 avx512f bmi2 lzcnt popcnt; do
  grep -qw $f /proc/cpuinfo && printf '%s ' $f; done; echo '(CPU flags)'
echo "--- rust"
rustc --version; cargo --version; rustfmt --version; cargo clippy --version
apt-cache policy rustc-1.97 | sed -n 1,3p
echo "--- java"
java -version 2>&1; javac -version 2>&1
readlink -f "$(command -v java)"
for t in javap jlink jimage jcmd jshell jfr; do
  printf '%-7s %s\n' "$t" "$(ls $J/bin/$t 2>/dev/null || echo missing)"
done
dpkg -l 'openjdk-21-*' | awk '/^ii/{print $2, $3}'
apt-cache policy openjdk-21-jdk-headless | sed -n 1,3p
echo "--- hsdis"
apt-cache search hsdis
apt-cache policy libhsdis0-fcml | sed -n 1,3p
echo "--- tools"
perf --version; gdb --version | head -1; strace -V | head -1
hyperfine --version; python3 --version

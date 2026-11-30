#!/bin/sh
# Does -XX:+PrintAssembly work with Ubuntu's hsdis package?
# Usage (on the VM): sh hsdis.sh   (after: sudo apt-get install libhsdis0-fcml)
set -e
cd ~/code/ch00-probe/java && javac -d /tmp/probe Hot.java && cd /tmp/probe
dpkg -L libhsdis0-fcml | grep -i '\.so'
ls -l /usr/lib/jvm/java-21-openjdk-amd64/lib/ | grep -i hsdis || true
F="-XX:+UnlockDiagnosticVMOptions -XX:CompileCommand=quiet"
F="$F -XX:CompileCommand=print,Hot::sum -XX:-TieredCompilation"
java $F Hot > /tmp/probe/asm.txt 2>&1
echo "PrintAssembly output: $(wc -l < asm.txt) lines"
grep -m3 -iE 'hsdis|Could not load' asm.txt || true
echo "--- excerpt (first instructions of C2's Hot::sum)"
grep -m1 -n 'Compiled method' asm.txt
grep -m1 -A40 -E '\[Verified Entry Point\]' asm.txt

#!/bin/sh
# A tour of the HotSpot tools this book compares cortado with: javap,
# unified logging (-Xlog), PrintCompilation, PrintAssembly through hsdis,
# perf, and jimage. Usage (on the VM): ./tools.sh
set -e
cd "$(dirname "$0")"
J=/usr/lib/jvm/java-21-openjdk-amd64
rm -rf out/tools && mkdir -p out/tools && javac -d out/tools Hello.java Hot.java
cd out/tools
echo "== javap -c: the bytecode of Hello.main"
javap -c Hello.class | sed -n '/main/,$p'
echo "== -Xlog:class+load (CDS off, Serial GC, log to a file)"
java -Xshare:off -XX:+UseSerialGC -Xlog:class+load:file=cl.txt Hello
head -3 cl.txt; echo ...; grep ' Hello ' cl.txt
echo "classes loaded: $(wc -l < cl.txt)"
echo "== -XX:+PrintCompilation (first lines, and Hot's own methods)"
java -XX:+UseSerialGC -XX:+PrintCompilation Hot > pc.txt
head -4 pc.txt; echo ...; grep 'Hot::' pc.txt
echo "== -XX:+PrintAssembly through hsdis: C2's code for Hot::sum"
ls -l $J/lib/server/hsdis-amd64.so
# -Xbatch: compile in the foreground, so the program cannot end before C2
# has finished (on a busy e2-micro it otherwise can).
java -XX:+UseSerialGC -XX:-TieredCompilation -Xbatch \
  -XX:+UnlockDiagnosticVMOptions -XX:PrintAssemblyOptions=intel \
  -XX:CompileCommand=quiet -XX:CompileCommand=print,Hot::sum Hot > asm.txt
# The first compile is an OSR one (marked %); show the normal one.
sed -n '/Compiled method (c2).*Hot::sum (/,$p' asm.txt > sum.txt
head -1 sum.txt
grep -m1 -A12 '\[Verified Entry Point\]' sum.txt
echo "PrintAssembly lines: $(wc -l < asm.txt)"
echo "== perf stat (software events: e2 machines have no PMU)"
# Ubuntu's kernel lets a normal user see no events until this is relaxed
# (it is back to 4 after a reboot).
sudo sysctl -q kernel.perf_event_paranoid=1
perf stat -e task-clock,context-switches,page-faults -- \
  java -XX:+UseSerialGC Hello 2>&1 | grep -E 'Hello|task-clock|context|faults|elapsed'
echo "== jimage: the class library cortado will load"
ls -l $J/lib/modules
jimage list $J/lib/modules | grep -c '\.class$'
jimage list $J/lib/modules | grep -m3 'java/lang/Object'

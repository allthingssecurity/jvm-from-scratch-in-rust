#!/bin/sh
# What x86's idiv does with Java's one awkward division, MIN_VALUE / -1:
# it traps (#DE, which Linux delivers as SIGFPE) instead of giving
# MIN_VALUE, as JVMS 6.5 idiv requires. Hence the check in the template.
# Usage (on the VM): ./idiv.sh
cd "$(dirname "$0")"
mkdir -p out
cat > out/idiv.s <<'S'
        .intel_syntax noprefix
        .globl main
main:   mov eax, 0x80000000
        mov ecx, -1
        cdq
        idiv ecx
        ret
S
gcc -o out/idiv out/idiv.s && ./out/idiv
echo "exit status $? (128 + $(kill -l FPE 2>/dev/null || echo 8): SIGFPE)"
cat > out/MinDiv.java <<'J'
public class MinDiv {
    static int div(int a, int b) { return a / b; }
    static int rem(int a, int b) { return a % b; }
    public static void main(String[] args) {
        System.out.println(div(Integer.MIN_VALUE, -1));
        System.out.println(rem(Integer.MIN_VALUE, -1));
    }
}
J
javac -d out out/MinDiv.java
echo "== cortado, every method compiled"
../cortado/target/release/cortado -Xjit:threshold=0,sync -cp out MinDiv
echo "== java -Xint"
java -Xint -cp out MinDiv

# Sourced by the other scripts: compiles the test programs into $W.
# Every HotSpot run in this chapter names its collector (-XX:+UseSerialGC),
# because HotSpot picks G1 on an e2-standard-2 and Serial on an e2-micro.
W=/tmp/ch01
mkdir -p $W
javac -d $W ~/code/ch01-why/java/*.java
GC=-XX:+UseSerialGC

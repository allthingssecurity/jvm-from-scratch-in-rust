#!/bin/sh
# Where Spring Boot asks a class for its ProtectionDomain: the launcher
# (Archive.create) and the start-up log (ApplicationHome), from javap.
# Usage (on the VM): ./pd.sh   (after ./build.sh)
cd "$(dirname "$0")"
L=org.springframework.boot.loader.launch
echo "== $L.Archive"
javap -c -p -cp app/target/hello.jar $L.Archive |
  grep -E 'getProtectionDomain|getCodeSource|Unable to determine' |
  sed 's/^ *[0-9]*: //'
B=$(ls out/exploded/BOOT-INF/lib/spring-boot-3*.jar)
echo "== org.springframework.boot.system.ApplicationHome"
javap -c -p -cp "$B" org.springframework.boot.system.ApplicationHome |
  grep -E 'getProtectionDomain|getCodeSource' | sed 's/^ *[0-9]*: //'

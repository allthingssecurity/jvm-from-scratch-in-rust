#!/bin/sh
# Build the Spring Boot app with Ubuntu's Maven: the fat jar
# app/target/hello.jar, and the same app exploded into out/exploded
# (classes and a lib/ of jars) for a plain class path.
# Needs: sudo apt-get install -y maven  (chapter 2's setup does not
# install it yet).
# Usage (on the VM): ./build.sh
set -e
cd "$(dirname "$0")"
mvn -q -B -f app/pom.xml -DskipTests package
rm -rf out/exploded && mkdir -p out/exploded
cd out/exploded
jar xf ../../app/target/hello.jar
ls BOOT-INF/lib | wc -l | sed 's/$/ jars in BOOT-INF\/lib/'
ls -l ../../app/target/hello.jar | awk '{print $5 " bytes, hello.jar"}'

#!/bin/sh
# What this chapter needs on top of chapter 2's lab (code/lab/setup-vm.sh):
# Maven to build the Spring Boot app (its first build downloads about
# 55 MB from Maven Central into ~/.m2), and two HTTP load generators,
# wrk and ab (apache2-utils). Run it once on the VM.
# Usage (on the VM): ./setup.sh
set -e
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_SUSPEND=1
sudo apt-get update -qq
sudo -E apt-get install -y -qq maven wrk apache2-utils >/dev/null
mvn -B -v | head -1
wrk -v 2>&1 | head -1
ab -V | head -1
java -version 2>&1 | head -2

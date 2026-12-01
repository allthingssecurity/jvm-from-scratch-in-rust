#!/bin/sh
# Compile the test programs and put Hello in a jar; the plugin classes
# for Loaders go to out/plugin, off the class path, without Missing.
# Usage (on the VM): ./compile.sh
set -e
cd "$(dirname "$0")"
rm -rf out/tests out/plugin out/hello.jar && mkdir -p out/tests out/plugin
javac -XDstringConcat=inline -parameters -d out/tests java/tests/*.java
javac -d out/plugin java/plugin/plugin/*.java
rm out/plugin/plugin/Missing.class
(cd out/tests && jar cf ../hello.jar Hello.class)

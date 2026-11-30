#!/bin/sh
# The classes HotSpot resolves first, in order: vmClasses::resolve_all
# walks VM_CLASSES_DO in src/hotspot/share/classfile/vmClassMacros.hpp.
# Read at the jdk21u tag of the lab's JDK, 21.0.13 (the list changed after
# jdk-21+35: java.lang.invoke.MethodHandleNatives$CallSiteContext is gone).
# Writes the binary names, one per line, to vmclasses.txt.
# Usage (on the VM): ./vmclasses.sh
set -e
cd "$(dirname "$0")"
U=https://raw.githubusercontent.com/openjdk/jdk21u/jdk-21.0.13-ga/src/hotspot/share/classfile
curl -fsS "$U/vmClassMacros.hpp" | sed -n '/#define VM_CLASSES_DO/,/^$/p' |
  grep -o 'do_klass([A-Za-z_0-9]*, *[a-z_A-Z0-9]*' |
  sed 's/.*, *//' > vmsymbols.txt
# The second column names a symbol; the class names are defined in
# vmSymbols.hpp (template) and vmIntrinsics.hpp (do_class).
curl -fsS "$U/vmSymbols.hpp" "$U/vmIntrinsics.hpp" > symbols.hpp
while read s; do
  grep -o "\(template\|do_class\)( *$s, *\"[^\"]*\")" symbols.hpp |
    head -1 | sed 's/.*"\(.*\)")/\1/' | tr / .
done < vmsymbols.txt > vmclasses.txt
rm vmsymbols.txt symbols.hpp
wc -l < vmclasses.txt

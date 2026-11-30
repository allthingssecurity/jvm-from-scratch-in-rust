#!/bin/sh
# How often javap's output for java.base shows each kind of constant,
# attribute and instruction: what the diff exercised.
# Usage (on the VM): ./features.sh [FILE]   (after ./diff.sh; FILE defaults
# to its javap output)
F=${1:-/tmp/ch03-diff/javap.txt}
count() { printf '%-36s %8s\n' "$1" "$(grep -cE -- "$2" "$F")"; }
for t in Utf8 Integer Float Long Double MethodHandle MethodType Dynamic \
  InvokeDynamic; do
  count "constant $t" "^ *#[0-9]+ = $t "
done
for a in StackMapTable "Exception table" LineNumberTable LocalVariableTable \
  LocalVariableTypeTable Signature Exceptions InnerClasses EnclosingMethod \
  NestHost NestMembers PermittedSubclasses Record BootstrapMethods \
  MethodParameters RuntimeVisibleAnnotations RuntimeInvisibleAnnotations \
  RuntimeVisibleParameterAnnotations RuntimeInvisibleParameterAnnotations \
  RuntimeVisibleTypeAnnotations RuntimeInvisibleTypeAnnotations \
  AnnotationDefault Deprecated Synthetic SourceDebugExtension; do
  count "$a" "^ *$a:"
done
count "frame_type = 255 (full frame)" "^ *frame_type = 255 "
for i in tableswitch lookupswitch invokedynamic; do
  count "instruction $i" "^ *[0-9]+: $i "
done
count "wide instructions" "^ *[0-9]+: (iinc|[ilfda]load|[ilfda]store|ret)_w "

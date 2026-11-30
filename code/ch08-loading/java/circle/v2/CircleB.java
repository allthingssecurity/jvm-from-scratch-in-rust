// Compiled as written, then compile.sh renames CircleZ to CircleA in the
// class file: a superclass cycle javac would not compile.
class CircleB extends CircleZ {
}

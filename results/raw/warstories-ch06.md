# War stories, chapter 6

## HotSpot's invokeinterface and the JVMS disagree on a default-method conflict

What happened: CallSide (Both implements Left, Right; version 2 of Right adds a default side() unrelated to
Left's) was expected to throw IncompatibleClassChangeError, as JVMS 6.5 invokeinterface says for "multiple
maximally-specific superinterface methods ... not abstract". HotSpot -Xint threw AbstractMethodError "Receiver
class Both does not define or inherit an implementation of the resolved method 'int side()' of interface Left.";
HotSpot in default mode the same. The same conflict through invokevirtual (CallSideV) gives ICCE "Conflicting
default methods: Left.side Right.side".

Evidence: results/raw/ch06-run-std2.txt (errors section, the -Xlog:defaultmethods=debug lines showing "Created 1
overpass methods", and the last line, HotSpot with its compilers).

Cause: klassItable::initialize_itable_for_interface skips overpass targets: `if (target == nullptr ||
!target->is_public() || target->is_abstract() || target->is_overpass())` ... "Leave it empty for
AbstractMethodError or other error." (klassVtable.cpp:1336-1339 at jdk-21+35). The vtable holds the overpass, the
itable does not. cortado follows the JVMS and throws ICCE through both instructions.

## javac 21 never emits the invokespecial chapter 5 promised

Chapter 5 left "private-method invokespecial" for chapter 6. javap on jvm2: javac 21 compiles a private call in
the same class as `invokevirtual bark` and a nestmate's call to a private method as `invokevirtual Virtual.peek`
(JEP 181). Only `--release 10` gives `invokespecial bark` and the `access$000` bridges. compile.sh now builds
Virtual.java both ways and run.sh shows both and runs the Java 10 classes on both JVMs.

## One itable scan was not enough

The first invokeinterface looked up only the interface that declares the resolved method. HotSpot's template
(templateTable_x86.cpp:3852 and 3871) scans the itable twice: first for the interface the instruction names (the
receiver must implement it, JVMS 6.5), then for the declaring interface. They differ when `Named.area` resolves to
`Shape.area`; a receiver that implements Shape but not Named must get ICCE. Entry::Interface now carries the named
interface and the check is made against `all_interfaces`.

## Removing a clone did not make virtual calls faster

The first benchmark gave 58.1 ns per virtual call against 37.3 ns per static call. The arm cloned the cache entry
(an Rc increment and decrement) on every call; borrowing it instead changed the virtual call to 56.3 ns, within
noise. The profile (results/raw/ch06-profile-std2.txt) has no hot line: the cost is a chain of dependent loads
(entry, resolved method, receiver slot, header, Rc<Class>, class, vtable buffer, entry, selected method) where
HotSpot's interpreter has the vtable inside the Klass.

## A JVMS quotation from an older edition

The draft quoted JVMS 5.4.2 as allowing "data structures internal to the implementation", such as method tables,
during preparation. That sentence is not in the SE 21 text; SE 21's 5.4.2 instead applies method selection (5.4.6)
during preparation to impose loading constraints. Code comment and chapter text were changed to the SE 21 wording.

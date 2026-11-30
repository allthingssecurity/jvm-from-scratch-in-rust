# War stories, chapter 5

## anewarray of Object

The first `Layouts` run stopped with `NoClassDefFoundError: java.lang.Object` at `anewarray`: `Object[] samples =
{...}` names java/lang/Object as the component, and class resolution tried to load it. Array classes do not need
their component loaded when it is Object (cortado's `Array.component` is None for it), so anewarray now builds the
array class name from the constant pool string instead of resolving the class.

## The initializer trace printed a running initializer twice

`-Xtrace:call` printed `Statics.<clinit>` twice: initialize() printed every initializer frame on top of the stack,
and the first one was still running when Out was loaded from inside it. It now prints only the frames that call
pushed. Evidence: the first results/raw/ch05-run-micro.txt (overwritten), reproduced and fixed the same hour.

## An e2-micro record that silently recorded nothing

One record.sh run of build.sh on jvm-micro4 produced an empty file (the SSH session failed), and the run.sh that
followed used the previous binary, so its trace still showed the old bug. Lesson kept for the rest of the book:
check that each record file has its header and the expected last line before quoting it.

## An SSH drop in the middle of a benchmark

`record.sh jvm2 ... bench.sh` lost its SSH connection during the Trees benchmark ("Connection reset by peer").
The benchmark now runs under nohup on the VM and record.sh saves its log afterwards
(results/raw/ch05-bench-std2.txt says so in its second line).

## cortado's 8-byte header beats HotSpot on two-reference nodes

JOL: a node with two references is 24 bytes in HotSpot (12-byte header, two 4-byte references, 4 bytes of
padding) and 16 in cortado; int[3] 32 against 24. Point, Square, Labelled, long[3] and byte[5] come out the same
size. results/raw/ch05-layout-std2.txt.

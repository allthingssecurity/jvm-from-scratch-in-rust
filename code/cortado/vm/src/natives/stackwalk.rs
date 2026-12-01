//! java.lang.StackWalker (chapter 20): Spring Boot finds its main class
//! with one, before it does anything else.
//!
//! The protocol is HotSpot's (stackwalk.cpp). Java calls callStackWalk
//! with an array to fill; the VM skips its own frames and the walker's,
//! fills a batch of frames (Class objects, or StackFrameInfo objects
//! whose MemberName and bci it sets), and calls back into Java's
//! doStackWalk with an "anchor" that names this walk. While that runs,
//! Java asks for more with fetchStackFrames and the anchor. The frames
//! are Thread::frames as Java sees them (`Vm::expand`: a compiled frame
//! of chapter 17 is one frame per method inlined in it), innermost
//! last; the walk is an index into them, kept under the anchor. Frames
//! that Java code pushes during the callback lie above it and do not
//! move it.
use super::{Native, int, r, reference};
use crate::abort::Abort;
use crate::heap::Ref;
use crate::interp::Frame;
use crate::object::{self, Kind};
use crate::runtime::Vm;

const ASW: &str = "java/lang/StackStreamFactory$AbstractStackWalker";
/// StackStreamFactory's modes.
const FILL_CLASS_REFS_ONLY: i64 = 0x2;
const SHOW_HIDDEN_FRAMES: i64 = 0x20;
const FILL_LIVE_STACK_FRAMES: i64 = 0x100;

pub(super) fn lookup(class: &str, name: &str, _desc: &str) -> Option<Native> {
    let f: Native = match (class, name) {
        // Java and the VM agree on the mode bits above.
        ("java/lang/StackStreamFactory", "checkStackWalkModes") => {
            |_, _, _| Ok(1)
        }
        // callStackWalk(long mode, int skipframes, ContinuationScope,
        // Continuation, int batchSize, int startIndex, T[] frames)
        (ASW, "callStackWalk") => |vm, t, a| {
            let (this, mode, skip) = (r(a[0]), a[1] as i64, a[3] as i32);
            let (batch, start, frames) = (a[6] as i32, a[7] as i32, r(a[8]));
            if mode & FILL_LIVE_STACK_FRAMES != 0 || r(a[5]) != 0 {
                let e = "StackWalker with live frames or a continuation";
                return Err(Abort::unsupported(e, 0));
            }
            let fs = vm.expand(&t.frames);
            let mut i = fs.len();
            while i > 0 && is_walker(vm, &fs, i - 1) {
                i -= 1;
            }
            i = i.saturating_sub(skip.max(0) as usize);
            let (end, next) = fill(vm, &fs, mode, i, batch, start, frames)?;
            vm.native.lock().unwrap().walk_count += 1;
            let anchor = vm.native.lock().unwrap().walk_count;
            vm.native.lock().unwrap().walks.insert(anchor, next);
            let args = [anchor, 0, a[3], a[6], a[7], int(end)];
            let d = "(JIIII)Ljava/lang/Object;";
            let result = vm.call_virtual(t, this, "doStackWalk", d, &args);
            vm.native.lock().unwrap().walks.remove(&anchor);
            Ok(reference(result? as Ref))
        },
        // fetchStackFrames(long mode, long anchor, int batchSize,
        // int startIndex, T[] frames): the end index.
        (ASW, "fetchStackFrames") => |vm, t, a| {
            let (mode, anchor) = (a[1] as i64, a[3]);
            let (batch, start, frames) = (a[5] as i32, a[6] as i32, r(a[7]));
            let Some(&i) = vm.native.lock().unwrap().walks.get(&anchor) else {
                let e = "doStackWalk: corrupted buffers on stack";
                return Err(Abort::exception("java.lang.InternalError", e));
            };
            let fs = vm.expand(&t.frames);
            let (end, next) = fill(vm, &fs, mode, i, batch, start, frames)?;
            vm.native.lock().unwrap().walks.insert(anchor, next);
            Ok(int(end))
        },
        _ => return None,
    };
    Some(f)
}

/// A frame of StackWalker's or of the stack walker's own classes, which
/// the walk leaves out (StackWalk::fetchFirstBatch).
fn is_walker(vm: &Vm, fs: &[Frame], i: usize) -> bool {
    let c = &fs[i].class;
    c.name == "java/lang/StackWalker"
        || c.name == ASW
        || c.super_class.is_some_and(|s| vm.classes[s].name == ASW)
}

/// Fills up to `batch` elements of `frames` from `start`, walking down
/// from frame `i` (exclusive); returns the end index and where the walk
/// stopped.
fn fill(
    vm: &mut Vm,
    fs: &[Frame],
    mode: i64,
    mut i: usize,
    batch: i32,
    start: i32,
    frames: Ref,
) -> Result<(i32, usize), Abort> {
    if frames == 0 {
        return Err(super::npe());
    }
    let len = vm.heap.get::<i32>(frames, object::LENGTH);
    let limit = start.saturating_add(batch.max(0)).min(len);
    let mut at = start.max(0);
    let base = object::array_base(Kind::Ref);
    while at < limit && i > 0 {
        i -= 1;
        let f = &fs[i];
        if f.method.hidden && mode & SHOW_HIDDEN_FRAMES == 0 {
            continue;
        }
        let slot = base + 4 * at as usize;
        if mode & FILL_CLASS_REFS_ONLY != 0 {
            let m = vm.mirror(f.method.class)?;
            vm.heap.put_ref(frames, slot, m);
        } else {
            let info = vm.heap.get::<u32>(frames, slot);
            if info == 0 {
                return Err(super::npe());
            }
            const SFI: &str = "java/lang/StackFrameInfo";
            let mn = vm.heap.get::<u32>(info, vm.off(SFI, "memberName"));
            vm.frame_member(mn, f.method)?;
            vm.heap.put::<i32>(info, vm.off(SFI, "bci"), f.pc as i32);
        }
        at += 1;
    }
    Ok((at, i))
}

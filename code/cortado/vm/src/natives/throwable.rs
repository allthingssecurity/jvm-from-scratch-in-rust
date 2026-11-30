//! The natives behind stack traces: Throwable.fillInStackTrace(int)
//! records the frames (JVM_FillInStackTrace), StackTraceElement turns
//! them into objects (JVM_InitStackTraceElementArray), and
//! NullPointerException asks for JEP 358's message
//! (JVM_GetExtendedNPEMessage). exception.rs does the work.
use super::{Native, r, reference};

pub(super) fn lookup(class: &str, name: &str, desc: &str) -> Option<Native> {
    let f: Native = match (class, name, desc) {
        (
            "java/lang/Throwable",
            "fillInStackTrace",
            "(I)Ljava/lang/Throwable;",
        ) => |vm, t, a| {
            vm.fill_in_stack_trace(&t.frames, r(a[0]));
            Ok(a[0])
        },
        ("java/lang/StackTraceElement", "initStackTraceElements", _) => {
            |vm, _, a| {
                vm.init_stack_trace_elements(r(a[0]), r(a[1]), a[2] as i32)?;
                Ok(0)
            }
        }
        ("java/lang/NullPointerException", "getExtendedNPEMessage", _) => {
            |vm, _, a| match vm.extended_npe_message(r(a[0])) {
                Some(m) => Ok(reference(vm.new_string(&m)?)),
                None => Ok(0),
            }
        }
        _ => return None,
    };
    Some(f)
}

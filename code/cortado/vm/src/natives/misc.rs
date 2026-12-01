//! jdk.internal.misc's other natives (VM, CDS, Signal,
//! ScopedMemoryAccess, PreviewFeatures) and the security ones the
//! boot touches.
use super::{Native, nothing, r};
use crate::abort::Abort;
use crate::heap::Ref;
use crate::interp::Thread;
use crate::runtime::Vm;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn lookup(class: &str, name: &str, desc: &str) -> Option<Native> {
    let f: Native = match (class, name, desc) {
        ("jdk/internal/misc/VM", "initialize", _) => nothing,
        ("jdk/internal/misc/VM", "latestUserDefinedLoader0", _) => {
            |_, _, _| Ok(0)
        }
        ("jdk/internal/misc/VM", "getuid" | "geteuid", _) => {
            |_, _, _| Ok(id_of("Uid:"))
        }
        ("jdk/internal/misc/VM", "getgid" | "getegid", _) => {
            |_, _, _| Ok(id_of("Gid:"))
        }
        // For Instant.now(): the nanoseconds since `offset` seconds after
        // the epoch, or -1 if that does not fit (JVM_GetNanoTimeAdjustment).
        ("jdk/internal/misc/VM", "getNanoTimeAdjustment", "(J)J") => {
            |_, _, a| {
                let d = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default();
                let diff = d.as_secs() as i64 - a[0] as i64;
                if !(-0x1_0000_0000 + 1..0x1_0000_0000).contains(&diff) {
                    return Ok(-1i64 as u64);
                }
                Ok((diff * 1_000_000_000 + i64::from(d.subsec_nanos())) as u64)
            }
        }
        ("jdk/internal/misc/VM", "getRuntimeArguments", _) => {
            |vm, _, _| Ok(u64::from(vm.new_ref_array("java/lang/String", &[])?))
        }
        // No class data sharing archive: cortado loads every class from
        // lib/modules, as HotSpot does with -Xshare:off.
        (
            "jdk/internal/misc/CDS",
            "isDumpingClassList0" | "isDumpingArchive0" | "isSharingEnabled0",
            _,
        ) => |_, _, _| Ok(0),
        ("jdk/internal/misc/CDS", "getRandomSeedForDumping", _) => {
            |_, _, _| Ok(0)
        }
        (
            "jdk/internal/misc/CDS",
            "initializeFromArchive"
            | "defineArchivedModules"
            | "logLambdaFormInvoker",
            _,
        ) => nothing,
        // Terminator.setup asks for HUP, INT and TERM handlers; since
        // chapter 15 cortado installs them (signals.rs).
        ("jdk/internal/misc/Signal", "findSignal0", _) => |vm, _, a| {
            let n = match vm.string(r(a[0])).as_str() {
                "HUP" => 1,
                "INT" => 2,
                "QUIT" => 3,
                "TERM" => 15,
                _ => -1,
            };
            Ok(super::int(n))
        },
        ("jdk/internal/misc/Signal", "handle0", _) => {
            |_, _, a| Ok(crate::signals::handle(a[0] as i32, a[1] as i64) as u64)
        }
        ("jdk/internal/misc/Signal", "raise0", _) => |_, _, a| {
            crate::signals::raise(a[0] as i32);
            Ok(0)
        },
        ("jdk/internal/misc/ScopedMemoryAccess", "registerNatives", _) => {
            nothing
        }
        // System.getenv: the environment as byte[][], name, value, name,
        // value (ProcessEnvironment_md.c).
        ("java/lang/ProcessEnvironment", "environ", "()[[B") => |vm, _, _| {
            use std::os::unix::ffi::OsStrExt;
            let mut all = Vec::new();
            for (k, v) in std::env::vars_os() {
                all.push(vm.new_bytes(k.as_bytes())?);
                all.push(vm.new_bytes(v.as_bytes())?);
            }
            let class = vm.array_class(crate::class::Loader::Boot, "[[B")?;
            let a = vm.new_array(class, all.len() as i32)?;
            let base = crate::object::array_base(crate::object::Kind::Ref);
            for (i, &b) in all.iter().enumerate() {
                vm.heap.put_ref(a, base + 4 * i, b);
            }
            Ok(u64::from(a))
        },
        // x86-64 has an 8-byte compare-and-swap (cmpxchg8b and cmpxchg).
        ("java/util/concurrent/atomic/AtomicLong", "VMSupportsCS8", _) => {
            |_, _, _| Ok(1)
        }
        ("jdk/internal/misc/PreviewFeatures", "isPreviewEnabled", _) => {
            |_, _, _| Ok(0)
        }
        (
            "java/security/AccessController",
            "getStackAccessControlContext",
            _,
        ) => |vm, t, _| Ok(u64::from(vm.stack_access_control_context(t)?)),
        (
            "java/security/AccessController",
            "getInheritedAccessControlContext",
            _,
        ) => |vm, _, _| {
            let at =
                vm.off("java/lang/Thread", "inheritedAccessControlContext");
            Ok(u64::from(vm.heap.get::<u32>(vm.thread_object, at)))
        },
        // Every class cortado loads has a null protection domain.
        ("java/security/AccessController", "getProtectionDomain", _) => {
            |_, _, _| Ok(0)
        }
        (
            "java/security/AccessController",
            "ensureMaterializedForStackWalk",
            _,
        ) => nothing,
        _ => return None,
    };
    Some(f)
}

/// The real user or group id, from /proc (what getuid(2) returns),
/// since cortado does not call the C library.
fn id_of(key: &str) -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = s.lines().find(|l| l.starts_with(key));
    let id = line.and_then(|l| l.split_whitespace().nth(1)?.parse().ok());
    id.unwrap_or(0)
}

impl Vm {
    /// JVM_GetStackAccessControlContext: the protection domains of the
    /// frames down to the first AccessController.executePrivileged. In
    /// cortado every class's domain is null (no class loader objects
    /// before chapter 12), so the answer is a context with no domains,
    /// privileged or not, as HotSpot answers for java.base's own frames.
    fn stack_access_control_context(
        &mut self,
        t: &mut Thread,
    ) -> Result<Ref, Abort> {
        let privileged = t.frames.iter().rev().find(|f| {
            &*f.method.class_name == "java/security/AccessController"
                && f.method.name == "executePrivileged"
        });
        let context = privileged.map(|f| t.stack[f.lp + 1] as Ref);
        if context == Some(0) {
            return Ok(0);
        }
        let id = self.load_with(crate::class::Loader::Boot, ACC)?;
        self.initialize(t, id)?;
        let r = self.new_object(id)?;
        self.heap.put_ref(
            r,
            self.off(ACC, "privilegedContext"),
            context.unwrap_or(0),
        );
        self.heap.put::<u8>(
            r,
            self.off(ACC, "isPrivileged"),
            u8::from(context.is_some()),
        );
        self.heap.put::<u8>(r, self.off(ACC, "isAuthorized"), 1);
        Ok(r)
    }
}

const ACC: &str = "java/security/AccessControlContext";

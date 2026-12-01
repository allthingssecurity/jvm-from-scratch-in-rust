//! What a Spring Boot start asks about the process and the system
//! (chapter 20): its pid, whether a process is alive, whether the
//! standard streams are terminals, the time zone, and the uptime and
//! start time that java.lang.management reports ("process running for").
use super::{Native, int, nothing, reference};

const VMM: &str = "sun/management/VMManagementImpl";

pub(super) fn lookup(class: &str, name: &str, _desc: &str) -> Option<Native> {
    let f: Native = match (class, name) {
        ("java/lang/ProcessImpl", "init")
        | ("java/lang/ProcessHandleImpl", "initNative") => nothing,
        ("java/lang/ProcessHandleImpl", "getCurrentPid0") => {
            |_, _, _| Ok(u64::from(std::process::id()))
        }
        // isAlive0(long pid): the start time in ms if alive, 0 if alive
        // with no known start time, -1 if not alive
        // (ProcessHandleImpl_unix.c).
        ("java/lang/ProcessHandleImpl", "isAlive0") => |_, _, a| {
            let pid = a[0] as i64;
            Ok(match start_ms(&format!("/proc/{pid}/stat")) {
                Some(ms) => ms,
                None if std::path::Path::new(&format!("/proc/{pid}"))
                    .exists() =>
                {
                    0
                }
                None => -1i64 as u64,
            })
        },
        // Console.ttyStatus: stdin 1, stdout 2, stderr 4 when a terminal
        // (Console_md.c).
        ("java/io/Console", "ttyStatus") => |_, _, _| {
            let mut s = 0;
            for (fd, bit) in [(0, 1), (1, 2), (2, 4)] {
                if crate::os::isatty(fd) {
                    s |= bit;
                }
            }
            Ok(int(s))
        },
        // getSystemTimeZoneID(String javaHome), as TimeZone_md.c finds
        // it: TZ, then the link /etc/localtime makes into zoneinfo, then
        // /etc/timezone; null makes Java fall back to GMT.
        ("java/util/TimeZone", "getSystemTimeZoneID") => {
            |vm, _, _| match time_zone() {
                Some(z) => Ok(reference(vm.new_string(&z)?)),
                None => Ok(0),
            }
        }
        // libmanagement's jmm version, JMM_VERSION 4.0.
        (VMM, "getVersion0") => |vm, _, _| Ok(reference(vm.new_string("4.0")?)),
        // The optional monitoring features (thread CPU time, contention
        // monitoring...) stay false: cortado measures none of them.
        (VMM, "initOptionalSupportFields") => nothing,
        (VMM, "getStartupTime") => {
            |_, _, _| Ok(start_ms("/proc/self/stat").unwrap_or(0))
        }
        (VMM, "getUptime0") => |_, _, _| {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64);
            Ok(now.saturating_sub(start_ms("/proc/self/stat").unwrap_or(now)))
        },
        _ => return None,
    };
    Some(f)
}

/// When a process started, in ms since the epoch: field 22 of its
/// /proc stat (clock ticks after boot) plus the boot time in /proc/stat.
fn start_ms(stat: &str) -> Option<u64> {
    let s = std::fs::read_to_string(stat).ok()?;
    // The command name, in parentheses, may hold spaces: count fields
    // from the last ')'.
    let rest = &s[s.rfind(')')? + 1..];
    let ticks: u64 = rest.split_whitespace().nth(19)?.parse().ok()?;
    let boot: u64 = std::fs::read_to_string("/proc/stat")
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("btime "))?
        .trim()
        .parse()
        .ok()?;
    // USER_HZ is 100 on Linux x86-64.
    Some(boot * 1000 + ticks * 10)
}

fn time_zone() -> Option<String> {
    if let Ok(tz) = std::env::var("TZ") {
        let tz = tz.trim_start_matches(':');
        if !tz.is_empty() {
            return Some(tz.to_string());
        }
    }
    if let Ok(link) = std::fs::read_link("/etc/localtime") {
        let l = link.to_string_lossy();
        if let Some(i) = l.find("zoneinfo/") {
            return Some(l[i + "zoneinfo/".len()..].to_string());
        }
    }
    let t = std::fs::read_to_string("/etc/timezone").ok()?;
    let t = t.trim();
    (!t.is_empty()).then(|| t.to_string())
}

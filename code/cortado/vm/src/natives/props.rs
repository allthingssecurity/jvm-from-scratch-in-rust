//! The system properties: jdk.internal.util.SystemProps$Raw asks the VM
//! for the properties the VM sets (vmProperties, HotSpot's
//! JVM_GetProperties) and the platform ones that libjava finds with the C
//! library (platformProperties, System.c and java_props_md.c). cortado
//! reads the same facts from the environment, /proc and /etc/passwd.
use super::{Native, reference};
use crate::abort::Abort;
use crate::class::ClassId;
use crate::heap::Ref;
use crate::runtime::Vm;
use classfile::Constant;
use std::io::IsTerminal;

const RAW: &str = "jdk/internal/util/SystemProps$Raw";

pub(super) fn lookup(class: &str, name: &str, _desc: &str) -> Option<Native> {
    let f: Native = match (class, name) {
        (RAW, "vmProperties") => |vm, _, _| {
            let p = vm.vm_properties();
            let mut refs = Vec::new();
            for (k, v) in &p {
                refs.push(vm.new_string(k)?);
                refs.push(vm.new_string(v)?);
            }
            Ok(reference(vm.new_ref_array("java/lang/String", &refs)?))
        },
        (RAW, "platformProperties") => {
            |vm, _, _| Ok(reference(vm.platform_properties()?))
        }
        _ => return None,
    };
    Some(f)
}

/// HotSpot's default java.library.path on Ubuntu (os_linux.cpp's
/// DEFAULT_LIBPATH with Debian's multiarch directories).
const LIBRARY_PATH: &str = "/usr/java/packages/lib:\
                            /usr/lib/x86_64-linux-gnu/jni:\
                            /lib/x86_64-linux-gnu:/usr/lib/x86_64-linux-gnu:\
                            /usr/lib/jni:/lib:/usr/lib";

impl Vm {
    fn vm_properties(&self) -> Vec<(String, String)> {
        let p = &self.props;
        let s = |k: &str, v: &str| (k.to_string(), v.to_string());
        vec![
            s(
                "java.vm.specification.name",
                "Java Virtual Machine Specification",
            ),
            s("java.vm.specification.vendor", "Oracle Corporation"),
            s("java.vm.specification.version", "21"),
            s("java.vm.name", "cortado"),
            s("java.vm.vendor", "A JVM from Scratch in Rust"),
            s("java.vm.version", env!("CARGO_PKG_VERSION")),
            s("java.vm.info", "interpreted mode"),
            s("jdk.debug", "release"),
            s("java.home", &p.java_home),
            s("sun.boot.library.path", &format!("{}/lib", p.java_home)),
            s("java.library.path", LIBRARY_PATH),
            s("java.class.path", &p.class_path),
            s("sun.java.command", &p.command),
            s("sun.java.launcher", "SUN_STANDARD"),
        ]
        .into_iter()
        .chain(p.defines.iter().cloned())
        .collect()
    }

    /// The value of a `static final int` with a ConstantValue: the
    /// `_xxx_NDX` indexes of SystemProps$Raw, which libjava's C code
    /// gets from a generated header and cortado reads from the class.
    fn constant_int(&self, id: ClassId, name: &str) -> Option<usize> {
        let c = &self.classes[id];
        let f = c.fields.iter().find(|f| f.name == name && f.is_static())?;
        match c.pool().get(f.constant?) {
            Some(Constant::Integer(v)) => usize::try_from(*v).ok(),
            _ => None,
        }
    }

    fn platform_properties(&mut self) -> Result<Ref, Abort> {
        let raw = self.known(RAW);
        let n = self
            .constant_int(raw, "FIXED_LENGTH")
            .expect("FIXED_LENGTH");
        let mut values: Vec<Option<String>> = vec![None; n];
        let (lang, country, encoding) = locale();
        let (user, home) = user();
        let tty = |t: bool| t.then(|| encoding.clone());
        let os_version = std::fs::read_to_string("/proc/sys/kernel/osrelease");
        let cwd = std::env::current_dir().map(|d| d.display().to_string());
        let set = [
            ("_display_language_NDX", Some(lang.clone())),
            ("_format_language_NDX", Some(lang)),
            ("_display_country_NDX", country.clone()),
            ("_format_country_NDX", country),
            ("_file_encoding_NDX", Some(encoding.clone())),
            ("_sun_jnu_encoding_NDX", Some(encoding.clone())),
            ("_stdout_encoding_NDX", tty(std::io::stdout().is_terminal())),
            ("_stderr_encoding_NDX", tty(std::io::stderr().is_terminal())),
            ("_os_name_NDX", Some("Linux".into())),
            ("_os_arch_NDX", Some("amd64".into())),
            ("_os_version_NDX", os_version.ok().map(|v| v.trim().into())),
            ("_java_io_tmpdir_NDX", Some("/tmp".into())),
            ("_line_separator_NDX", Some("\n".into())),
            ("_file_separator_NDX", Some("/".into())),
            ("_path_separator_NDX", Some(":".into())),
            ("_sun_arch_data_model_NDX", Some("64".into())),
            ("_sun_cpu_endian_NDX", Some("little".into())),
            ("_sun_io_unicode_encoding_NDX", Some("UnicodeLittle".into())),
            ("_user_dir_NDX", cwd.ok()),
            ("_user_home_NDX", Some(home)),
            ("_user_name_NDX", Some(user)),
        ];
        for (k, v) in set {
            if let Some(i) = self.constant_int(raw, k) {
                values[i] = v;
            }
        }
        let mut refs = Vec::new();
        for v in values {
            refs.push(match v {
                Some(s) => self.new_string(&s)?,
                None => 0,
            });
        }
        self.new_ref_array("java/lang/String", &refs)
    }
}

/// The language, country and character set of LC_ALL, LC_CTYPE or LANG,
/// as libjava's ParseLocale finds them: `C.UTF-8` is English with no
/// country, in UTF-8; plain `C` or `POSIX` is ASCII, which glibc calls
/// ANSI_X3.4-1968; `de_DE.UTF-8` is German, Germany, UTF-8.
fn locale() -> (String, Option<String>, String) {
    let var = ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "C".to_string());
    let (name, codeset) = match var.split_once('.') {
        Some((n, c)) => (
            n.to_string(),
            Some(c.split('@').next().unwrap_or(c).to_string()),
        ),
        None => (var.clone(), None),
    };
    let encoding = match codeset.as_deref().map(str::to_ascii_lowercase) {
        Some(c) if c == "utf-8" || c == "utf8" => "UTF-8".to_string(),
        Some(_) => codeset.unwrap_or_default(),
        None if name == "C" || name == "POSIX" => "ANSI_X3.4-1968".to_string(),
        None => "ISO-8859-1".to_string(),
    };
    if name == "C" || name == "POSIX" {
        return ("en".to_string(), None, encoding);
    }
    let (lang, country) = match name.split_once('_') {
        Some((l, c)) => (l.to_string(), Some(c.to_string())),
        None => (name, None),
    };
    (lang, country, encoding)
}

/// The user's name and home directory, from /etc/passwd as getpwuid(3)
/// reads it, for the real user id; $USER and $HOME if that fails.
fn user() -> (String, String) {
    let status =
        std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let uid = status
        .lines()
        .find(|l| l.starts_with("Uid:"))
        .and_then(|l| l.split_whitespace().nth(1).map(str::to_string));
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let entry = passwd
        .lines()
        .map(|l| l.split(':').collect::<Vec<_>>())
        .find(|f| f.len() > 5 && Some(f[2]) == uid.as_deref());
    match entry {
        Some(f) => (f[0].to_string(), f[5].to_string()),
        None => (
            std::env::var("USER").unwrap_or_else(|_| "?".into()),
            std::env::var("HOME").unwrap_or_else(|_| "?".into()),
        ),
    }
}

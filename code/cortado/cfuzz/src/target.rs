//! What the fuzzer runs on each input, and what it says about it: a
//! verdict, one line. Inputs that bring a verdict the fuzzer has not seen
//! before are kept, which is the only feedback a build without coverage
//! gets.
use crate::print;
use classfile::{Attribute, ClassFile, bytecode, descriptor};
use std::path::{Path, PathBuf};
use vm::{BootPath, ClassPath, DEFAULT_HEAP, Kind, Trace, Verify, Vm};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Classfile,
    Jimage,
    Verify,
    Jit,
}

impl Which {
    pub fn parse(s: &str) -> Option<Which> {
        match s {
            "classfile" => Some(Which::Classfile),
            "jimage" => Some(Which::Jimage),
            "verify" => Some(Which::Verify),
            "jit" => Some(Which::Jit),
            _ => None,
        }
    }
}

pub fn modules() -> PathBuf {
    std::env::var_os("JAVA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| "/usr/lib/jvm/java-21-openjdk-amd64".into())
        .join("lib/modules")
}

/// The class parser, then everything that reads what it returned without
/// checking again: every instruction decoded, every descriptor parsed,
/// and cjavap's printer (which is what a reader of a class file sees).
pub fn classfile(input: &[u8]) -> String {
    let cf = match ClassFile::parse(input) {
        Ok(cf) => cf,
        Err(e) => return format!("error {}", kind(&format!("{:?}", e.reason))),
    };
    let mut n = 0;
    for m in cf.methods.iter().chain(&cf.fields) {
        let d = cf.pool.utf8(m.descriptor).unwrap_or("");
        n += usize::from(descriptor::method(d).is_some());
        n += usize::from(descriptor::field(d).is_some());
        for a in &m.attributes {
            if let Attribute::Code(c) = a {
                n += bytecode::instructions(&c.code).count();
            }
        }
    }
    let mut j = print::Javap::new(&cf);
    j.class();
    let printed = j.out.take();
    std::hint::black_box((n, printed.len()));
    "ok".to_string()
}

/// `Truncated { wanted: 3, left: 1 }` -> `Truncated`.
fn kind(debug: &str) -> &str {
    let end = debug.find([' ', '(', '{']).unwrap_or(debug.len());
    &debug[..end]
}

/// The jimage reader: open, list (the first 4096 entries), look each of
/// the first 64 up by name and read it, and look up a few fixed names.
pub fn jimage(input: &[u8]) -> String {
    let image = match jimage::Image::from_bytes(input.to_vec()) {
        Ok(i) => i,
        Err(e) => return format!("open {}", kind(&format!("{:?}", e.reason))),
    };
    let mut found = 0;
    for name in [
        "/java.base/java/lang/Object.class",
        "/java.base/module-info.class",
        "/packages/java.lang/java.base",
        "",
        "/",
    ] {
        if let Ok(Some(l)) = image.find(name) {
            found += 1;
            let _ = image.resource(&l);
        }
    }
    let n = image.header.table_length.min(4096);
    let mut bad = 0;
    for i in 0..n {
        let off = image.attribute_offset(i);
        if off == 0 {
            continue;
        }
        let Ok(l) = image.location(off) else {
            bad += 1;
            continue;
        };
        let Ok(name) = image.name(&l) else {
            bad += 1;
            continue;
        };
        if i < 64 {
            match image.find(&name) {
                Ok(Some(l2)) => {
                    let _ = image.resource(&l2);
                }
                _ => bad += 1,
            }
        }
    }
    match image.entries() {
        Ok(v) => format!(
            "open ok, {} entries, {found} found, bad {}",
            v.len().min(9),
            bad.min(9)
        ),
        Err(e) => format!("entries {}", kind(&format!("{:?}", e.reason))),
    }
}

/// A VM that has not booted (as for -Xload): the class path's classes
/// on top of lib/modules, verification on for them. With `compile`, the
/// `jit` target: every method of a class the verifier accepts goes
/// through the template JIT and the optimizing JIT too (both compile
/// only what verified).
pub struct VerifyVm {
    vm: Vm,
    class_path: String,
    runs: usize,
    compile: bool,
}

impl VerifyVm {
    pub fn new(class_path: &str, compile: bool) -> Result<VerifyVm, String> {
        Ok(VerifyVm {
            vm: new_vm(class_path)?,
            class_path: class_path.to_string(),
            runs: 0,
            compile,
        })
    }

    /// A fresh VM: after a panic, and every 1000 classes (each class the
    /// fuzzer defines stays in the VM's table).
    pub fn renew(&mut self) {
        if let Ok(vm) = new_vm(&self.class_path) {
            self.vm = vm;
        }
        self.runs = 0;
    }

    pub fn run(&mut self, input: &[u8]) -> String {
        self.runs += 1;
        if self.runs > 1000 {
            self.renew();
        }
        match self.vm.define_and_link(input) {
            Ok(id) if self.compile => {
                let (_, refused) = self.vm.compile_class(id);
                let mut why: Vec<String> =
                    refused.iter().map(|r| shape(r)).collect();
                why.sort();
                why.dedup();
                if why.is_empty() {
                    "ok, compiled".to_string()
                } else {
                    format!("ok, not compiled: {}", why.join("; "))
                }
            }
            Ok(_) => "ok".to_string(),
            Err(e) => match &e.kind {
                Kind::Exception(c, m) => format!("{c}: {}", flat(m)),
                _ => format!("{e}"),
            },
        }
    }
}

fn new_vm(class_path: &str) -> Result<Vm, String> {
    let image = jimage::Image::open(Path::new(&modules()))
        .map_err(|e| format!("{}: {e}", modules().display()))?;
    let boot = BootPath {
        patch: ClassPath::default(),
        image: Some(image),
    };
    let mut vm = Vm::new(
        boot,
        ClassPath::parse(class_path),
        Trace::default(),
        DEFAULT_HEAP,
    );
    vm.set_verify(Verify::default());
    vm.set_heap(vm::DEFAULT_INITIAL, false, false);
    Ok(vm)
}

/// A VerifyError's message on one line: the headline, Location and
/// Reason, without the frames and the bytes (VerifyAll.java does the
/// same with HotSpot's).
pub fn flat(m: &str) -> String {
    let mut v = Vec::new();
    for l in m.lines() {
        let t = l.trim();
        if t == "Current Frame:" || t == "Stackmap Frame:" || t == "Bytecode:" {
            break;
        }
        if !t.is_empty() && t != "Exception Details:" {
            v.push(t);
        }
    }
    v.join(" | ")
}

/// The verdict with numbers taken out, so that `Bad local variable type
/// at 12` and `at 14` count as one kind of input.
pub fn shape(verdict: &str) -> String {
    let verdict = verdict.split(" | ").next().unwrap_or("");
    let v: String = verdict
        .chars()
        .map(|c| if c.is_ascii_digit() { '#' } else { c })
        .collect();
    v.chars().take(120).collect()
}

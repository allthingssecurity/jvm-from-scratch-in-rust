//! `-Xtrace:metadata` (chapter 20): what cortado keeps in Rust's heap for
//! its classes, counted the way HotSpot's `jcmd VM.metaspace` counts its
//! own. Sizes are what the structures hold (`size_of` and lengths), not
//! what malloc adds around each allocation; the report counts the
//! allocations so that the difference can be estimated.
use crate::class::{Entry, MethodRef};
use crate::runtime::Vm;
use classfile::stackmap::{Frame, FrameKind, VType};
use classfile::{Attribute, Constant};
use std::mem::{size_of, size_of_val};
use std::sync::OnceLock;

#[derive(Default)]
struct Census {
    parts: Vec<(&'static str, usize)>,
    allocations: usize,
}

impl Census {
    fn add(&mut self, what: &'static str, bytes: usize, allocations: usize) {
        self.allocations += allocations;
        match self.parts.iter_mut().find(|p| p.0 == what) {
            Some(p) => p.1 += bytes,
            None => self.parts.push((what, bytes)),
        }
    }
}

const POOL: &str = "constant pools (entries)";
const TEXT: &str = "UTF-8 constants: text";
const UNITS: &str = "UTF-8 constants: UTF-16 copy";
const CACHE: &str = "resolution caches (2 per entry)";
const CODE: &str = "Code attributes (the parsed file)";
const MAPS: &str = "StackMapTables (parsed)";
const ATTRS: &str = "other attributes (shallow)";
const METHODS: &str = "Method structs, names, code copies";
const TABLES: &str = "vtables and itables";
const OTHER: &str = "Class structs, fields, members";
const REFMAPS: &str = "reference maps (chapter 13)";

impl Vm {
    /// `-Xtrace:metadata`'s report.
    pub fn metadata_report(&self) -> String {
        let mut c = Census::default();
        let n = self.classes.len();
        for class in self.classes.iter() {
            c.add(OTHER, size_of_val(*class) + class.name.len(), 2);
            let cache = size_of::<OnceLock<Entry>>() * class.cache.len()
                + size_of::<OnceLock<MethodRef>>() * class.special.len();
            c.add(CACHE, cache, 2);
            for f in &class.fields {
                c.add(OTHER, size_of_val(f) + f.name.len(), 2);
            }
            if let Some(file) = &class.file {
                pool(&mut c, file);
                for m in file.methods.iter().chain(&file.fields) {
                    c.add(OTHER, size_of_val(m), 1);
                    attributes(&mut c, &m.attributes);
                }
                attributes(&mut c, &file.attributes);
            }
            for m in &class.methods {
                method(&mut c, m);
            }
            if let Some(v) = class.vtable.get() {
                c.add(TABLES, size_of_val(&v[..]), 1);
            }
            for i in class.itable.get().into_iter().flatten() {
                c.add(TABLES, size_of_val(i) + size_of_val(&i.methods[..]), 1);
            }
        }
        let held = self.class_path.held_bytes();
        let total: usize = c.parts.iter().map(|p| p.1).sum::<usize>() + held;
        let kb = |b: usize| (b + 512) >> 10;
        let mut out = format!("[metadata] {n} classes\n");
        c.parts.sort_by_key(|p| std::cmp::Reverse(p.1));
        for (what, bytes) in &c.parts {
            out += &format!("[metadata]   {what:<36} {:>9} KB\n", kb(*bytes));
        }
        out += &format!(
            "[metadata]   {:<36} {:>9} KB\n",
            "jar files held whole (class path)",
            kb(held)
        );
        out += &format!(
            "[metadata] in all {} KB in about {} allocations \
             ({} bytes per class)\n",
            kb(total),
            c.allocations,
            total / n.max(1)
        );
        out += &format!(
            "[metadata] bytes each: Constant {}, cache slots {} + {}, \
             Attribute {}, Method {}, Class {}",
            size_of::<Constant>(),
            size_of::<OnceLock<Entry>>(),
            size_of::<OnceLock<MethodRef>>(),
            size_of::<Attribute>(),
            size_of::<crate::class::Method>(),
            size_of::<crate::class::Class>()
        );
        out
    }
}

fn pool(c: &mut Census, file: &classfile::ClassFile) {
    let entries = file.pool.count();
    // The entries and each one's file offset (constant.rs).
    let each = size_of::<Constant>() + size_of::<usize>();
    c.add(POOL, entries * each, 2);
    for (_, k) in file.pool.iter() {
        if let Constant::Utf8(u) = k {
            c.add(TEXT, u.text.len(), 1);
            let b = u.held_units();
            c.add(UNITS, b, usize::from(b > 0));
        }
    }
}

fn attributes(c: &mut Census, all: &[Attribute]) {
    c.add(ATTRS, size_of_val(all), 1);
    for a in all {
        match a {
            Attribute::Code(code) => {
                let b = code.code.len() + size_of_val(&code.handlers[..]);
                c.add(CODE, b, 2);
                attributes(c, &code.attributes);
            }
            Attribute::StackMapTable(frames) => stack_map(c, frames),
            Attribute::LineNumberTable(v) => {
                c.add(ATTRS, size_of_val(&v[..]), 1);
            }
            Attribute::LocalVariableTable(v)
            | Attribute::LocalVariableTypeTable(v) => {
                c.add(ATTRS, size_of_val(&v[..]), 1);
            }
            Attribute::RuntimeVisibleAnnotations(v)
            | Attribute::RuntimeInvisibleAnnotations(v) => {
                c.add(ATTRS, size_of_val(&v[..]), 1);
            }
            Attribute::Other { bytes, .. } => c.add(ATTRS, bytes.len(), 1),
            _ => {}
        }
    }
}

fn stack_map(c: &mut Census, frames: &[Frame]) {
    c.add(MAPS, size_of_val(frames), 1);
    let vt = size_of::<VType>();
    for f in frames {
        match &f.kind {
            FrameKind::Append(v) => c.add(MAPS, vt * v.len(), 1),
            FrameKind::Full { locals, stack } => {
                c.add(MAPS, vt * (locals.len() + stack.len()), 2);
            }
            _ => {}
        }
    }
}

fn method(c: &mut Census, m: &MethodRef) {
    let b = size_of_val(*m)
        + m.name.len()
        + m.descriptor.len()
        + m.code.len()
        + size_of_val(&m.handlers[..])
        + size_of_val(&m.lines[..])
        + size_of_val(&m.locals[..]);
    c.add(METHODS, b, 7);
    if let Some(Some(maps)) = m.ref_maps.get() {
        let mut b = 0;
        for s in maps.values() {
            b += size_of::<(usize, crate::gc::Slots)>()
                + s.locals.len()
                + s.stack.len();
        }
        c.add(REFMAPS, b, 1 + 2 * maps.len());
    }
}

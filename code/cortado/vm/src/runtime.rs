//! The VM: its class table, its heap, class loading, resolution of
//! classes, fields and methods, and the entry point that runs `main`.
use crate::abort::Abort;
use crate::class::{
    Array, Class, ClassId, ClassPath, Entry, FieldRef, Method, java_signature,
};
use crate::heap::Heap;
use crate::interp::{Frame, STACK_SLOTS, Thread};
use crate::object::{self, Kind};
use classfile::ClassFile;
use classfile::descriptor::{self, FieldType};
use std::collections::HashMap;
use std::rc::Rc;

/// What `-Xtrace:` asked to print (on stderr, so a program's own output
/// stays as it is).
#[derive(Debug, Clone, Copy, Default)]
pub struct Trace {
    /// `-Xtrace:class`: each class loaded, like `-Xlog:class+load`.
    pub class: bool,
    /// `-Xtrace:call`: each method entered, natives included.
    pub call: bool,
    /// `-Xtrace:layout`: each class's field offsets, like JOL's output.
    pub layout: bool,
    /// `-Xtrace:heap`: how full the heap is when the program ends.
    pub heap: bool,
}

impl Trace {
    /// `class,call`; returns None for a name it does not know.
    pub fn parse(s: &str) -> Option<Trace> {
        let mut t = Trace::default();
        for what in s.split(',') {
            match what {
                "class" => t.class = true,
                "call" => t.call = true,
                "layout" => t.layout = true,
                "heap" => t.heap = true,
                _ => return None,
            }
        }
        Some(t)
    }
}

/// The heap size when `-Xmx` does not give one.
pub const DEFAULT_HEAP: usize = 64 << 20;

pub struct Vm {
    pub(crate) classes: Vec<Rc<Class>>,
    by_name: HashMap<String, ClassId>,
    class_path: ClassPath,
    pub(crate) heap: Heap,
    pub trace: Trace,
}

/// What a full heap throws, with HotSpot's message.
pub fn out_of_memory() -> Abort {
    Abort::exception("java.lang.OutOfMemoryError", "Java heap space")
}

impl Vm {
    pub fn new(class_path: ClassPath, trace: Trace, heap_size: usize) -> Vm {
        Vm {
            classes: Vec::new(),
            by_name: HashMap::new(),
            class_path,
            heap: Heap::new(heap_size),
            trace,
        }
    }

    pub fn class(&self, id: ClassId) -> &Rc<Class> {
        &self.classes[id]
    }

    /// Loads a class from the class path, its superclass first (JVMS 5.3.5
    /// step 3), or returns the one already loaded. Loading also prepares
    /// it (JVMS 5.4.2): its fields get offsets and its static fields a
    /// zeroed block in the heap.
    pub fn load(&mut self, name: &str) -> Result<ClassId, Abort> {
        if let Some(&id) = self.by_name.get(name) {
            return Ok(id);
        }
        if name.starts_with('[') {
            return self.array_class(name);
        }
        let not_found = || {
            let n = name.replace('/', ".");
            Abort::exception("java.lang.NoClassDefFoundError", n)
        };
        let (bytes, source) =
            self.class_path.find(name).ok_or_else(not_found)?;
        let file = ClassFile::parse(&bytes).map_err(|e| {
            let msg = format!("{e} in class file {name}");
            Abort::exception("java.lang.ClassFormatError", msg)
        })?;
        if file.name() != name {
            let msg = format!("{name} (wrong name: {})", file.name());
            return Err(Abort::exception(
                "java.lang.NoClassDefFoundError",
                msg,
            ));
        }
        // Without the JDK there is no java.lang.Object to load: our classes
        // stop there. Chapter 10 loads the real one from lib/modules.
        let super_class = match file.super_name() {
            None | Some("java/lang/Object") => None,
            Some(s) => Some(self.load(s)?),
        };
        let super_end =
            super_class.map_or(object::HEADER, |s| self.classes[s].fields_end);
        let id = self.classes.len();
        let mut class = Class::new(id, file, super_class, super_end)?;
        if class.static_size > 0 {
            class.statics = self
                .heap
                .alloc(class.static_size)
                .ok_or_else(out_of_memory)?;
        }
        if self.trace.class {
            eprintln!(
                "[class,load] {} source: {source}",
                name.replace('/', ".")
            );
        }
        self.by_name.insert(name.to_string(), id);
        self.classes.push(Rc::new(class));
        if self.trace.layout {
            self.print_layout(id);
        }
        Ok(id)
    }

    /// JVMS 5.3.3: the VM creates array classes itself, from their names
    /// (`[I`, `[[I`, `[LPoint;`), after loading the component class.
    pub fn array_class(&mut self, name: &str) -> Result<ClassId, Abort> {
        if let Some(&id) = self.by_name.get(name) {
            return Ok(id);
        }
        let Some(FieldType::Array(inner)) = descriptor::field(name) else {
            let e = format!("{name} is not an array type");
            return Err(Abort::exception("java.lang.NoClassDefFoundError", e));
        };
        let component = match *inner {
            FieldType::Object(ref c) if c == "java/lang/Object" => None,
            FieldType::Object(ref c) => Some(self.load(c)?),
            FieldType::Array(_) => Some(self.array_class(&name[1..])?),
            _ => None,
        };
        let array = Array {
            elem: Kind::of(&inner),
            component,
        };
        let id = self.classes.len();
        self.by_name.insert(name.to_string(), id);
        self.classes
            .push(Rc::new(Class::new_array(id, name, array)));
        if self.trace.layout {
            let (base, size) =
                (object::array_base(array.elem), array.elem.size());
            eprintln!(
                "[layout] {name} array: length at 8, elements from \
                 {base}, element size {size}"
            );
        }
        Ok(id)
    }

    /// JVMS 5.4.3.1, class resolution, for new, anewarray, multianewarray.
    pub(crate) fn resolve_class(
        &mut self,
        from: &Class,
        index: u16,
    ) -> Result<ClassId, Abort> {
        let Some(name) = from.pool().class_name(index) else {
            let e = format!("constant pool index {index} is not a Class");
            return Err(Abort::exception("java.lang.VerifyError", e));
        };
        let id = self.load(name)?;
        let _ = from.cache[usize::from(index)].set(Entry::Class(id));
        Ok(id)
    }

    /// JVMS 5.4.3.2, field resolution: the field in the class the Fieldref
    /// names, or in the nearest superclass that declares it. (Fields of
    /// superinterfaces come with interfaces, chapter 6.) The interpreter
    /// caches the result, for a static field only once its class is
    /// initialized.
    pub(crate) fn resolve_field(
        &mut self,
        from: &Class,
        index: u16,
        is_static: bool,
    ) -> Result<FieldRef, Abort> {
        let Some((class, name, desc)) = from.member_ref(index) else {
            let e = format!("constant pool index {index} is not a Fieldref");
            return Err(Abort::exception("java.lang.VerifyError", e));
        };
        let mut id = self.load(class)?;
        let (owner, f) = loop {
            let c = &self.classes[id];
            if let Some(f) = c.field(name, desc) {
                break (id, f);
            }
            id = c.super_class.ok_or_else(|| {
                let e = "java.lang.NoSuchFieldError";
                Abort::exception(e, name.to_string())
            })?;
        };
        if f.is_static() != is_static {
            let which = if is_static { "static" } else { "non-static" };
            let msg = format!("Expected {which} field {class}.{name}");
            let e = "java.lang.IncompatibleClassChangeError";
            return Err(Abort::exception(e, msg));
        }
        Ok(FieldRef {
            class: owner,
            offset: f.offset,
            kind: f.kind,
            is_static,
        })
    }

    /// JVMS 5.4.3.3, method resolution, for invokestatic: load the class
    /// the Methodref names, then look for the method in it and in its
    /// superclasses. The interpreter caches the result once the method's
    /// class is initialized.
    pub(crate) fn resolve_static(
        &mut self,
        from: &Class,
        index: u16,
    ) -> Result<Rc<Method>, Abort> {
        let m = self.resolve_method(from, index)?;
        if !m.is_static() {
            let msg = format!("Expected static method '{}'", m.java_name());
            let e = "java.lang.IncompatibleClassChangeError";
            return Err(Abort::exception(e, msg));
        }
        Ok(m)
    }

    /// invokespecial, for constructors only in this chapter: `<init>` of
    /// one of our classes, or java.lang.Object's, which does nothing.
    /// super.m() and private methods arrive with chapter 6.
    pub(crate) fn resolve_special(
        &mut self,
        from: &Class,
        index: u16,
    ) -> Result<Entry, Abort> {
        let entry = match from.member_ref(index) {
            Some(("java/lang/Object", "<init>", "()V")) => Entry::ObjectInit,
            Some((_, "<init>", _)) => {
                let m = self.resolve_method(from, index)?;
                Entry::Method(m)
            }
            _ => {
                let e = "invokespecial of a method other than <init>";
                return Err(Abort::unsupported(e, 6));
            }
        };
        let _ = from.cache[usize::from(index)].set(entry.clone());
        Ok(entry)
    }

    fn resolve_method(
        &mut self,
        from: &Class,
        index: u16,
    ) -> Result<Rc<Method>, Abort> {
        let Some((class, name, desc)) = from.member_ref(index) else {
            let e = format!("constant pool index {index} is not a Methodref");
            return Err(Abort::exception("java.lang.VerifyError", e));
        };
        let id = self.load(class)?;
        self.find_method(id, name, desc).ok_or_else(|| {
            let sig = java_signature(class, name, desc);
            Abort::exception("java.lang.NoSuchMethodError", format!("'{sig}'"))
        })
    }

    /// The method `name desc` in class `id` or the nearest superclass
    /// that declares it (JVMS 5.4.3.3 step 2).
    fn find_method(
        &self,
        mut id: ClassId,
        name: &str,
        desc: &str,
    ) -> Option<Rc<Method>> {
        loop {
            let c = &self.classes[id];
            if let Some(m) = c.method(name, desc) {
                return Some(m.clone());
            }
            id = c.super_class?;
        }
    }

    /// Whether a value of class `from` may be stored where class `to` is
    /// expected (JVMS 6.5 aastore's rules); `to` None is Object.
    pub(crate) fn assignable(
        &self,
        from: ClassId,
        to: Option<ClassId>,
    ) -> Result<bool, Abort> {
        let Some(to) = to else { return Ok(true) };
        if from == to {
            return Ok(true);
        }
        let (f, t) = (&self.classes[from], &self.classes[to]);
        match (f.array, t.array) {
            // An array of S fits an array of T if S's references fit T's.
            (Some(a), Some(b)) => match (a.elem, b.elem) {
                (Kind::Ref, Kind::Ref) => match (a.component, b.component) {
                    (_, None) => Ok(true),
                    (None, Some(_)) => Ok(false),
                    (Some(x), y) => self.assignable(x, y),
                },
                _ => Ok(false),
            },
            (None, None) if t.is_interface() => {
                Err(Abort::unsupported("a store check against an interface", 6))
            }
            (None, None) => {
                let mut c = f.super_class;
                while let Some(id) = c {
                    if id == to {
                        return Ok(true);
                    }
                    c = self.classes[id].super_class;
                }
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    /// Runs a static method of a class with these argument slots and
    /// returns its result slot (0 for void). The class is initialized
    /// first (JVMS 5.5: invoking a static method is a trigger).
    pub fn call(
        &mut self,
        class: &str,
        name: &str,
        desc: &str,
        args: &[u64],
    ) -> Result<u64, Abort> {
        let id = self.load(class)?;
        let m = self
            .find_method(id, name, desc)
            .filter(|m| m.is_static())
            .ok_or_else(|| {
                let sig = java_signature(class, name, desc);
                Abort::exception(
                    "java.lang.NoSuchMethodError",
                    format!("'{sig}'"),
                )
            })?;
        if self.trace.call {
            eprintln!("[call] {}", m.full_name());
        }
        let mut t = Thread::new(STACK_SLOTS);
        t.stack[..args.len()].copy_from_slice(args);
        let class = self.classes[m.class].clone();
        let sp = m.max_locals;
        t.frames.push(Frame {
            lp: 0,
            sp,
            pc: 0,
            method: m,
            class,
            initializer: false,
        });
        self.initialize(&mut t.frames, id, sp)?;
        self.interpret(&mut t)
    }

    /// JVMS 5.2: run `public static void main(String[])`. Its argument is
    /// null: a String[] needs strings (chapter 10).
    pub fn run_main(&mut self, class: &str) -> Result<(), Abort> {
        self.call(class, "main", "([Ljava/lang/String;)V", &[0])
            .map(|_| ())
    }

    /// `-Xtrace:heap`'s line.
    pub fn heap_report(&self) -> String {
        let h = &self.heap;
        format!(
            "[heap] {} of {} bytes used, {} objects and arrays",
            h.used(),
            h.size(),
            h.count
        )
    }

    /// `-Xtrace:layout`: where each field of a class's instances and
    /// static block is, in the spirit of JOL's `internals` output.
    fn print_layout(&self, id: ClassId) {
        let c = &self.classes[id];
        let mut rows = vec![
            (object::MARK, 4, String::new(), "(header: mark)".to_string()),
            (
                object::CLASS,
                4,
                String::new(),
                "(header: class)".to_string(),
            ),
        ];
        let mut chain = Some(id);
        while let Some(k) = chain {
            let k = &self.classes[k];
            for f in k.fields.iter().filter(|f| !f.is_static()) {
                let t = descriptor::field(&f.descriptor)
                    .map_or(String::new(), |t| t.to_string());
                let name = format!("{}.{}", k.name, f.name);
                rows.push((f.offset, f.kind.size(), t, name));
            }
            chain = k.super_class;
        }
        rows.sort_by_key(|r| r.0);
        eprintln!("[layout] {} instance, {} bytes:", c.name, c.instance_size);
        eprintln!("[layout]  OFF  SZ  TYPE              DESCRIPTION");
        let mut end = 0;
        let line = |off: usize, sz: usize, t: &str, d: &str| {
            eprintln!("[layout] {off:4} {sz:3}  {t:17} {d}");
        };
        for (off, size, t, d) in &rows {
            if *off > end {
                line(end, off - end, "", "(gap)");
            }
            line(*off, *size, t, d);
            end = off + size;
        }
        if c.instance_size > end {
            line(end, c.instance_size - end, "", "(padding)");
        }
        if c.static_size > 0 {
            eprintln!(
                "[layout] {} statics, {} bytes at heap offset {}",
                c.name, c.static_size, c.statics
            );
        }
    }
}

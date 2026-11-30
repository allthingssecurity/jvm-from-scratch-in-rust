//! The VM: its class table, class loading, method resolution, and the
//! entry point that runs `main`.
use crate::abort::Abort;
use crate::class::{Class, ClassId, ClassPath, Entry, Method, java_signature};
use crate::interp::{Frame, STACK_SLOTS, Thread};
use classfile::ClassFile;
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
}

impl Trace {
    /// `class,call`; returns None for a name it does not know.
    pub fn parse(s: &str) -> Option<Trace> {
        let mut t = Trace::default();
        for what in s.split(',') {
            match what {
                "class" => t.class = true,
                "call" => t.call = true,
                _ => return None,
            }
        }
        Some(t)
    }
}

pub struct Vm {
    pub(crate) classes: Vec<Rc<Class>>,
    by_name: HashMap<String, ClassId>,
    class_path: ClassPath,
    pub trace: Trace,
}

impl Vm {
    pub fn new(class_path: ClassPath, trace: Trace) -> Vm {
        Vm {
            classes: Vec::new(),
            by_name: HashMap::new(),
            class_path,
            trace,
        }
    }

    pub fn class(&self, id: ClassId) -> &Rc<Class> {
        &self.classes[id]
    }

    /// Loads a class from the class path, its superclass first (JVMS 5.3.5
    /// step 3), or returns the one already loaded.
    pub fn load(&mut self, name: &str) -> Result<ClassId, Abort> {
        if let Some(&id) = self.by_name.get(name) {
            return Ok(id);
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
        if file
            .methods
            .iter()
            .any(|m| file.pool.utf8(m.name) == Some("<clinit>"))
        {
            let what = format!("the static initializer of {name}");
            return Err(Abort::unsupported(what, 5));
        }
        let id = self.classes.len();
        let class = Class::new(id, file, super_class)?;
        if self.trace.class {
            eprintln!(
                "[class,load] {} source: {source}",
                name.replace('/', ".")
            );
        }
        self.by_name.insert(name.to_string(), id);
        self.classes.push(Rc::new(class));
        Ok(id)
    }

    /// JVMS 5.4.3.3, method resolution, for invokestatic: load the class
    /// the Methodref names, then look for the method in it and in its
    /// superclasses. The result is cached in the constant pool cache.
    pub(crate) fn resolve_static(
        &mut self,
        from: &Class,
        index: u16,
    ) -> Result<Rc<Method>, Abort> {
        let Some((class, name, desc)) = from.member_ref(index) else {
            let e = format!("constant pool index {index} is not a Methodref");
            return Err(Abort::exception("java.lang.VerifyError", e));
        };
        let id = self.load(class)?;
        let m = self.find_method(id, name, desc).ok_or_else(|| {
            let sig = java_signature(class, name, desc);
            Abort::exception("java.lang.NoSuchMethodError", format!("'{sig}'"))
        })?;
        if !m.is_static() {
            let msg = format!("Expected static method '{}'", m.java_name());
            let e = "java.lang.IncompatibleClassChangeError";
            return Err(Abort::exception(e, msg));
        }
        let entry = Entry::Method(m.clone());
        let _ = from.cache[usize::from(index)].set(entry);
        Ok(m)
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

    /// Runs a static method of a class with these argument slots and
    /// returns its result slot (0 for void).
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
        t.frames.push(Frame {
            lp: 0,
            sp: m.max_locals,
            pc: 0,
            method: m,
            class,
        });
        self.interpret(&mut t)
    }

    /// JVMS 5.2: run `public static void main(String[])`. Its argument is
    /// null: a String[] needs arrays (chapter 5) and strings (chapter 10).
    pub fn run_main(&mut self, class: &str) -> Result<(), Abort> {
        self.call(class, "main", "([Ljava/lang/String;)V", &[0])
            .map(|_| ())
    }
}

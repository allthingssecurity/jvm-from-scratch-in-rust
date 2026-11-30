//! Classes and methods as the interpreter sees them: loaded from the class
//! path, parsed by the classfile crate, and linked lazily, one constant
//! pool entry at a time, the first time an instruction uses it.
use crate::abort::Abort;
use crate::natives::{self, Native};
use classfile::access;
use classfile::descriptor;
use classfile::{Attribute, ClassFile, Constant, Member};
use std::cell::OnceCell;
use std::path::PathBuf;
use std::rc::Rc;

/// The index of a class in the VM's class table.
pub type ClassId = usize;

/// Where classes come from: the directories of `-cp`, searched in order.
/// (Chapter 8 adds the JDK's lib/modules and class loaders.)
#[derive(Debug, Clone, Default)]
pub struct ClassPath {
    dirs: Vec<PathBuf>,
}

impl ClassPath {
    /// `a:b:c`, as for `java -cp`.
    pub fn parse(s: &str) -> ClassPath {
        let dirs = s.split(':').filter(|d| !d.is_empty()).map(PathBuf::from);
        ClassPath {
            dirs: dirs.collect(),
        }
    }

    /// The bytes of `name.class` (`name` in internal form, `a/b/C`) and
    /// the directory they came from.
    pub fn find(&self, name: &str) -> Option<(Vec<u8>, String)> {
        self.dirs.iter().find_map(|d| {
            let bytes = std::fs::read(d.join(format!("{name}.class"))).ok()?;
            Some((bytes, d.display().to_string()))
        })
    }
}

/// A loaded class.
pub struct Class {
    pub id: ClassId,
    pub name: String,
    pub file: ClassFile,
    pub super_class: Option<ClassId>,
    pub methods: Vec<Rc<Method>>,
    /// Resolved constant pool entries, indexed like the pool and filled
    /// the first time an instruction uses an entry (JVMS 5.4.3: once
    /// resolution succeeds, the same entry always resolves the same way).
    /// HotSpot keeps the same thing in its ConstantPoolCache.
    pub(crate) cache: Box<[OnceCell<Entry>]>,
}

/// What a constant pool entry resolved to. Chapter 5 adds fields.
#[derive(Clone)]
pub(crate) enum Entry {
    Method(Rc<Method>),
}

/// A method, ready to run.
pub struct Method {
    pub class: ClassId,
    pub class_name: Rc<str>,
    pub name: String,
    pub descriptor: String,
    pub access: u16,
    pub max_stack: usize,
    pub max_locals: usize,
    pub code: Box<[u8]>,
    /// Slots the arguments take on the caller's operand stack: one per
    /// parameter, two for a long or double (JVMS 2.6.1), and `this`.
    pub arg_slots: usize,
    /// Slots the return value takes: 0 (void), 1 or 2.
    pub ret_slots: usize,
    /// The Rust function behind a native method, if cortado has one.
    pub native: Option<Native>,
}

impl Method {
    pub fn is_static(&self) -> bool {
        self.access & access::STATIC != 0
    }

    pub fn is_native(&self) -> bool {
        self.access & access::NATIVE != 0
    }

    /// `Fib.fib(I)I`, for traces; natives say so.
    pub fn full_name(&self) -> String {
        let native = if self.is_native() { " (native)" } else { "" };
        let (c, n, d) = (&self.class_name, &self.name, &self.descriptor);
        format!("{c}.{n}{d}{native}")
    }

    /// `int Fib.fib(int)`: how HotSpot names a method in error messages.
    pub fn java_name(&self) -> String {
        java_signature(&self.class_name, &self.name, &self.descriptor)
    }
}

/// `'int Fib.fib(int)'`-style names, as in HotSpot's NoSuchMethodError.
pub fn java_signature(class: &str, name: &str, desc: &str) -> String {
    let Some(d) = descriptor::method(desc) else {
        return format!("{class}.{name}{desc}");
    };
    let ret = d.ret.map_or("void".to_string(), |t| t.to_string());
    let params: Vec<String> = d.params.iter().map(|t| t.to_string()).collect();
    let class = class.replace('/', ".");
    format!("{ret} {class}.{name}({})", params.join(", "))
}

impl Class {
    /// Builds the class from its parsed file. `id` is its place in the
    /// class table; `super_class` was loaded first (JVMS 5.3.5).
    pub fn new(
        id: ClassId,
        file: ClassFile,
        super_class: Option<ClassId>,
    ) -> Result<Class, Abort> {
        let name = file.name().to_string();
        let class_name: Rc<str> = name.as_str().into();
        let methods = file
            .methods
            .iter()
            .map(|m| method(&file, id, &class_name, m).map(Rc::new))
            .collect::<Result<_, _>>()?;
        let cache = (0..file.pool.count()).map(|_| OnceCell::new()).collect();
        Ok(Class {
            id,
            name,
            file,
            super_class,
            methods,
            cache,
        })
    }

    /// The method this class declares with this name and descriptor.
    pub fn method(&self, name: &str, desc: &str) -> Option<&Rc<Method>> {
        self.methods
            .iter()
            .find(|m| m.name == name && m.descriptor == desc)
    }

    /// The class name, method name and descriptor of a Methodref or
    /// InterfaceMethodref (JVMS 4.4.2). The parser checked the indexes.
    pub fn member_ref(&self, index: u16) -> Option<(&str, &str, &str)> {
        let pool = &self.file.pool;
        let (class, nat) = match pool.get(index)? {
            Constant::Methodref {
                class,
                name_and_type,
            }
            | Constant::InterfaceMethodref {
                class,
                name_and_type,
            }
            | Constant::Fieldref {
                class,
                name_and_type,
            } => (*class, *name_and_type),
            _ => return None,
        };
        let (name, desc) = pool.name_and_type(nat)?;
        Some((pool.class_name(class)?, name, desc))
    }
}

fn method(
    file: &ClassFile,
    class: ClassId,
    class_name: &Rc<str>,
    m: &Member,
) -> Result<Method, Abort> {
    let name = file.pool.utf8(m.name).unwrap_or("").to_string();
    let descriptor = file.pool.utf8(m.descriptor).unwrap_or("").to_string();
    // The parser checked the descriptor (JVMS 4.3.3).
    let d = descriptor::method(&descriptor).ok_or_else(|| {
        Abort::exception("java.lang.ClassFormatError", descriptor.clone())
    })?;
    let this = usize::from(m.access & access::STATIC == 0);
    let code = m.attributes.iter().find_map(|a| match a {
        Attribute::Code(c) => Some(c),
        _ => None,
    });
    let native = if m.access & access::NATIVE != 0 {
        natives::lookup(class_name, &name, &descriptor)
    } else {
        None
    };
    Ok(Method {
        class,
        class_name: class_name.clone(),
        max_stack: code.map_or(0, |c| usize::from(c.max_stack)),
        max_locals: code.map_or(0, |c| usize::from(c.max_locals)),
        code: code.map_or(Box::default(), |c| c.code.clone().into()),
        arg_slots: d.param_slots() + this,
        ret_slots: d.ret.as_ref().map_or(0, |t| t.slots()),
        name,
        descriptor,
        access: m.access,
        native,
    })
}

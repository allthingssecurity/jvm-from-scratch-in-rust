//! Classes and methods as the interpreter sees them: loaded from the class
//! path, parsed by the classfile crate, and linked lazily, one constant
//! pool entry at a time, the first time an instruction uses it.
use crate::abort::Abort;
use crate::heap::Ref;
use crate::natives::{self, Native};
use crate::object::{self, Kind};
use classfile::access;
use classfile::descriptor;
use classfile::{Attribute, ClassFile, Constant, ConstantPool, Member};
use std::cell::{Cell, OnceCell};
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

/// A loaded class, or an array class the VM made (JVMS 5.3.3).
pub struct Class {
    pub id: ClassId,
    pub name: String,
    /// The class file; None for an array class, which has none.
    pub file: Option<ClassFile>,
    pub super_class: Option<ClassId>,
    pub methods: Vec<Rc<Method>>,
    /// The fields this class declares, with their offsets: instance
    /// fields in each object, static fields in the block at `statics`.
    pub fields: Vec<Field>,
    /// Where this class's instance fields end; a subclass's start there.
    pub fields_end: usize,
    /// Bytes per instance: header and fields, rounded up to 8.
    pub instance_size: usize,
    /// Bytes of static fields, and the heap block that holds them (0 if
    /// there are none). Preparation (JVMS 5.4.2) allocates it, zeroed.
    pub static_size: usize,
    pub statics: Ref,
    /// For an array class, its element kind and component class.
    pub array: Option<Array>,
    /// Set when initialization starts (JVMS 5.5, simplified: chapter 8
    /// adds the states, the lock and the errors).
    pub(crate) initialized: Cell<bool>,
    /// Resolved constant pool entries, indexed like the pool and filled
    /// the first time an instruction uses an entry (JVMS 5.4.3: once
    /// resolution succeeds, the same entry always resolves the same way).
    /// HotSpot keeps the same thing in its ConstantPoolCache.
    pub(crate) cache: Box<[OnceCell<Entry>]>,
}

/// A field as declared in its class, placed.
pub struct Field {
    pub name: String,
    pub descriptor: String,
    pub access: u16,
    pub kind: Kind,
    pub offset: usize,
    /// The ConstantValue attribute of a static field (JVMS 4.7.2).
    pub constant: Option<u16>,
}

impl Field {
    pub fn is_static(&self) -> bool {
        self.access & access::STATIC != 0
    }
}

/// What an array class holds.
#[derive(Debug, Clone, Copy)]
pub struct Array {
    pub elem: Kind,
    /// The class of the elements of a reference array: `Point` for
    /// `[LPoint;`, `[I` for `[[I`; None for primitives and for
    /// java.lang.Object, which cortado cannot load before chapter 10.
    pub component: Option<ClassId>,
}

/// What a constant pool entry resolved to.
#[derive(Clone)]
pub(crate) enum Entry {
    Method(Rc<Method>),
    /// java.lang.Object's constructor, which does nothing. Chapter 10
    /// loads the real Object and runs its real `<init>`.
    ObjectInit,
    Class(ClassId),
    Field(FieldRef),
}

/// A resolved field: where it is and what it holds. For a static field,
/// `class` is the class that declares it, whose block holds it.
#[derive(Clone, Copy)]
pub(crate) struct FieldRef {
    pub class: ClassId,
    pub offset: usize,
    pub kind: Kind,
    pub is_static: bool,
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
    /// class table; its superclass was loaded first (JVMS 5.3.5), and
    /// `super_end` is where that superclass's instance fields end.
    pub fn new(
        id: ClassId,
        file: ClassFile,
        super_class: Option<ClassId>,
        super_end: usize,
    ) -> Result<Class, Abort> {
        let name = file.name().to_string();
        let class_name: Rc<str> = name.as_str().into();
        let methods = file
            .methods
            .iter()
            .map(|m| method(&file, id, &class_name, m).map(Rc::new))
            .collect::<Result<_, _>>()?;
        let (fields, fields_end, static_size) = fields(&file, super_end);
        let cache = (0..file.pool.count()).map(|_| OnceCell::new()).collect();
        Ok(Class {
            id,
            name,
            file: Some(file),
            super_class,
            methods,
            fields,
            fields_end,
            instance_size: fields_end.next_multiple_of(8),
            static_size,
            statics: 0,
            array: None,
            initialized: Cell::new(false),
            cache,
        })
    }

    /// An array class: no file, no methods, no fields; "initialized"
    /// from the start, since it has no initializer (JVMS 5.5).
    pub fn new_array(id: ClassId, name: &str, array: Array) -> Class {
        Class {
            id,
            name: name.to_string(),
            file: None,
            super_class: None,
            methods: Vec::new(),
            fields: Vec::new(),
            fields_end: object::HEADER,
            instance_size: 0,
            static_size: 0,
            statics: 0,
            array: Some(array),
            initialized: Cell::new(true),
            cache: Box::default(),
        }
    }

    /// The constant pool. Only classes with code have their methods run,
    /// and those all came from class files.
    pub fn pool(&self) -> &ConstantPool {
        &self.file.as_ref().expect("an array class has no pool").pool
    }

    /// The class's access flags; an array class's are not needed here.
    pub fn access(&self) -> u16 {
        self.file.as_ref().map_or(0, |f| f.access)
    }

    pub fn is_interface(&self) -> bool {
        self.file.as_ref().is_some_and(|f| f.is_interface())
    }

    /// The field this class declares with this name and descriptor.
    pub fn field(&self, name: &str, desc: &str) -> Option<&Field> {
        self.fields
            .iter()
            .find(|f| f.name == name && f.descriptor == desc)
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
        let pool = &self.file.as_ref()?.pool;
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

/// Preparation's half of layout (JVMS 5.4.2): instance fields after the
/// superclass's, static fields in a block of their own, both placed by
/// object::layout. Returns the fields, the end of the instance fields
/// and the size of the static block.
fn fields(file: &ClassFile, super_end: usize) -> (Vec<Field>, usize, usize) {
    let mut fields: Vec<Field> = file
        .fields
        .iter()
        .map(|m| {
            let name = file.pool.utf8(m.name).unwrap_or("").to_string();
            let descriptor =
                file.pool.utf8(m.descriptor).unwrap_or("").to_string();
            // The parser checked the descriptor (JVMS 4.3.2).
            let kind = descriptor::field(&descriptor)
                .map_or(Kind::Int, |t| Kind::of(&t));
            let constant = m.attributes.iter().find_map(|a| match a {
                Attribute::ConstantValue(i) => Some(*i),
                _ => None,
            });
            Field {
                name,
                descriptor,
                access: m.access,
                kind,
                offset: 0,
                constant,
            }
        })
        .collect();
    let mut place = |statics: bool, start: usize| {
        let which: Vec<usize> = (0..fields.len())
            .filter(|&i| fields[i].is_static() == statics)
            .collect();
        let kinds: Vec<Kind> = which.iter().map(|&i| fields[i].kind).collect();
        let (offsets, end) = object::layout(start, &kinds);
        for (&i, off) in which.iter().zip(offsets) {
            fields[i].offset = off;
        }
        end
    };
    let fields_end = place(false, super_end);
    let static_size = place(true, 0);
    (fields, fields_end, static_size)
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

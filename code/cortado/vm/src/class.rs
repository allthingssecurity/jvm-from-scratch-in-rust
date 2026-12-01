//! Classes and methods as the interpreter sees them: loaded by the boot
//! class loader from lib/modules or by the application class loader from
//! the class path, parsed by the classfile crate, and linked lazily, one
//! constant pool entry at a time, the first time an instruction uses it.
use crate::abort::Abort;
use crate::heap::Ref;
use crate::natives::{self, Native};
use crate::object::{self, Kind};
use crate::sync::Cell;
use classfile::access;
use classfile::attribute::{Handler, LineNumber, LocalVariable};
use classfile::descriptor;
use classfile::{Attribute, ClassFile, Constant, ConstantPool, Member};
use jimage::Image;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::OnceLock;

/// The index of a class in the VM's class table.
pub type ClassId = usize;

/// A class or a method, as everything in the VM refers to it. cortado
/// unloads no class, so once made, classes and their methods live as
/// long as the process: a `&'static` reference, which threads share
/// without counting (chapter 15; until chapter 14 they were `Rc`s, and
/// an `Arc`'s atomic count on every call made calls half again as
/// slow).
pub type ClassRef = &'static Class;
pub type MethodRef = &'static Method;

/// Whether `a` and `b` are the same method, not two equal ones.
pub fn same_method(a: &Method, b: &Method) -> bool {
    std::ptr::eq(a, b)
}

/// The most classes a VM holds (Spring Boot loads about 7,000).
const MAX_CLASSES: usize = 1 << 17;

/// The class table (chapter 15): every thread reads it on nearly every
/// instruction, so reading takes no lock. A class, once in, is there for
/// good (cortado unloads nothing), so the table is an array of slots
/// that are each written once, and a count; new classes are added by the
/// thread holding the loader lock (loader.rs).
pub struct ClassTable {
    slots: Box<[OnceLock<ClassRef>]>,
    len: std::sync::atomic::AtomicUsize,
}

#[allow(clippy::len_without_is_empty)]
impl ClassTable {
    pub fn new() -> ClassTable {
        ClassTable {
            slots: (0..MAX_CLASSES).map(|_| OnceLock::new()).collect(),
            len: Default::default(),
        }
    }

    pub fn len(&self) -> usize {
        self.len.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Adds class `c`, whose id must be the next index.
    pub fn push(&self, c: ClassRef) {
        let id = c.id;
        assert_eq!(id, self.len(), "a class out of turn");
        if self.slots[id].set(c).is_err() {
            panic!("cortado: class table slot {id} taken twice");
        }
        self.len.store(id + 1, std::sync::atomic::Ordering::Release);
    }

    pub fn get(&self, id: ClassId) -> Option<&ClassRef> {
        self.slots.get(id)?.get()
    }

    pub fn iter(&self) -> impl Iterator<Item = &ClassRef> {
        (0..self.len()).filter_map(|i| self.slots[i].get())
    }
}

impl Default for ClassTable {
    fn default() -> ClassTable {
        ClassTable::new()
    }
}

impl std::ops::Index<ClassId> for ClassTable {
    type Output = ClassRef;
    #[inline(always)]
    fn index(&self, id: ClassId) -> &ClassRef {
        match self.slots[id].get() {
            Some(c) => c,
            None => panic!("cortado: no class {id}"),
        }
    }
}

/// The class loaders cortado has (JVMS 5.3). A class is named by its
/// name and its defining loader together: the boot loader's
/// java/lang/Object and an application class called java/lang/Object
/// would be two classes. With the first three that cannot happen, since
/// each asks its parent first, as the JDK's built-in loaders do; a
/// program's own loader decides for itself, in Java.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Loader {
    /// The bootstrap loader of JVMS 5.3.1: java.base, from lib/modules.
    Boot,
    /// The JDK's platform class loader (chapter 12): the modules of
    /// lib/modules that the module graph gives to it, such as java.sql.
    Platform,
    /// The JDK's application class loader: the class path.
    App,
    /// A class loader of the program's own (JVMS 5.3.2, chapter 20): a
    /// ClassLoader object that defined a class, numbered in the order
    /// the VM met it. The objects are in `Shared::program_loaders`.
    Program(u32),
}

/// The names of the program's loaders, for messages: each is fixed when
/// the VM first meets the loader, and never changes.
static PROGRAM_LOADER_NAMES: std::sync::RwLock<Vec<String>> =
    std::sync::RwLock::new(Vec::new());

impl Loader {
    /// HotSpot's name for it in messages (loader_name_and_id): a
    /// program's loader is its class and identity hash,
    /// `'demo.MyLoader' @1b6d3586`.
    pub fn name(self) -> String {
        match self {
            Loader::Boot => "'bootstrap'".into(),
            Loader::Platform => "'platform'".into(),
            Loader::App => "'app'".into(),
            Loader::Program(i) => {
                let names = PROGRAM_LOADER_NAMES.read().expect("names");
                names.get(i as usize).cloned().unwrap_or_default()
            }
        }
    }

    /// Records the name of the program's loader number `i`.
    pub(crate) fn set_program_name(i: u32, name: String) {
        let mut names = PROGRAM_LOADER_NAMES.write().expect("names");
        if names.len() <= i as usize {
            names.resize(i as usize + 1, String::new());
        }
        names[i as usize] = name;
    }
}

/// Where classes come from: the directories and jar files of `-cp`,
/// searched in order (jars since chapter 20).
#[derive(Debug, Clone, Default)]
pub struct ClassPath {
    elements: Vec<Element>,
}

#[derive(Clone)]
enum Element {
    Dir(PathBuf),
    /// A jar's directory is read once, when the class path is made.
    Jar(PathBuf, std::sync::Arc<zip::Archive>),
}

impl std::fmt::Debug for Element {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Element::Dir(d) => write!(f, "Dir({})", d.display()),
            Element::Jar(j, _) => write!(f, "Jar({})", j.display()),
        }
    }
}

impl ClassPath {
    /// `a:b.jar:c`, as for `java -cp`. A file is read as a jar; one
    /// that is not a zip file is left out, as the JDK's URLClassPath
    /// leaves it out.
    pub fn parse(s: &str) -> ClassPath {
        let elements = s
            .split(':')
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .filter_map(|p| {
                if !p.is_file() {
                    return Some(Element::Dir(p));
                }
                let jar = zip::Archive::open(&p).ok()?;
                Some(Element::Jar(p, std::sync::Arc::new(jar)))
            });
        ClassPath {
            elements: elements.collect(),
        }
    }

    /// The java launcher's wildcard: an element `dir/*` stands for the
    /// jar files in `dir` (JLI_WildcardExpandClasspath), here sorted by
    /// name; the launcher expands it before the VM or the JDK sees it.
    pub fn expand(s: &str) -> String {
        let mut out = Vec::new();
        for e in s.split(':') {
            let Some(dir) = e.strip_suffix("*") else {
                out.push(e.to_string());
                continue;
            };
            let d = if dir.is_empty() { "." } else { dir };
            let mut jars: Vec<String> = std::fs::read_dir(d)
                .into_iter()
                .flatten()
                .filter_map(|x| x.ok())
                .map(|x| x.file_name().to_string_lossy().into_owned())
                .filter(|n| n.ends_with(".jar") || n.ends_with(".JAR"))
                .map(|n| format!("{dir}{n}"))
                .collect();
            jars.sort();
            out.extend(jars);
        }
        out.join(":")
    }

    /// The bytes of the jar files it holds in memory (chapter 20).
    pub fn held_bytes(&self) -> usize {
        self.elements
            .iter()
            .map(|e| match e {
                Element::Jar(_, jar) => jar.held_bytes(),
                Element::Dir(_) => 0,
            })
            .sum()
    }

    /// The bytes of `name.class` (`name` in internal form, `a/b/C`) and
    /// where they came from, as a URL (`file:/home/user/out/`, or the
    /// jar's `file:` URL), the way HotSpot's -Xlog:class+load names it.
    pub fn find(&self, name: &str) -> Option<(Vec<u8>, String)> {
        self.elements.iter().find_map(|e| match e {
            Element::Dir(d) => {
                let file = d.join(format!("{name}.class"));
                let bytes = std::fs::read(file).ok()?;
                let abs = std::path::absolute(d).unwrap_or_else(|_| d.clone());
                Some((bytes, format!("file:{}/", abs.display())))
            }
            Element::Jar(j, jar) => {
                let entry = jar.find(&format!("{name}.class"))?;
                let bytes = jar.read(entry).ok()?;
                let abs = std::path::absolute(j).unwrap_or_else(|_| j.clone());
                Some((bytes, format!("file:{}", abs.display())))
            }
        })
    }
}

/// What the boot loader searches (HotSpot's ClassLoader::load_class):
/// first the directories of `--patch-module java.base=DIR`, then
/// java.base in the JDK's lib/modules. HotSpot looks only in java.base
/// too until the module graph exists (Universe::is_module_initialized);
/// chapter 12 builds the module graph.
#[derive(Default)]
pub struct BootPath {
    pub patch: ClassPath,
    pub image: Option<Image>,
}

impl BootPath {
    /// Like ClassPath::find, in module `module` of lib/modules (chapter
    /// 12: the module graph says which). A class there is
    /// `jrt:/module`.
    pub fn find(
        &self,
        name: &str,
        module: Option<&str>,
    ) -> Result<Option<(Vec<u8>, String)>, Abort> {
        if let Some(found) = self.patch.find(name) {
            return Ok(Some(found));
        }
        let (Some(image), Some(module)) = (&self.image, module) else {
            return Ok(None);
        };
        let path = format!("/{module}/{name}.class");
        // A broken lib/modules is not something the program did.
        let broken = |e: jimage::Error| {
            let msg = format!("lib/modules: {path}: {e}");
            Abort::exception("java.lang.InternalError", msg)
        };
        let Some(l) = image.find(&path).map_err(broken)? else {
            return Ok(None);
        };
        let bytes = image.resource(&l).map_err(broken)?;
        Ok(Some((bytes, format!("jrt:/{module}"))))
    }
}

/// Where a class is on its way from loaded to initialized (JVMS 5.4,
/// 5.5). Only forward, except that any step can end in Erroneous.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Parsed, its superclass and superinterfaces loaded, its fields laid
    /// out.
    Loaded,
    /// Prepared (static fields allocated) and given its vtable and itable.
    Linked,
    /// Its initializer is running. JVMS 5.5 says "by thread T"; with one
    /// thread that is always this one (chapter 15 adds the others).
    BeingInitialized,
    Initialized,
    /// Initialization failed (JVMS 5.5 steps 7 and 11); every later use
    /// throws NoClassDefFoundError.
    Erroneous,
}

impl crate::sync::Word for State {
    fn to_word(self) -> u64 {
        self as u64
    }
    fn from_word(w: u64) -> State {
        match w {
            0 => State::Loaded,
            1 => State::Linked,
            2 => State::BeingInitialized,
            3 => State::Initialized,
            _ => State::Erroneous,
        }
    }
}

/// A loaded class, or an array class the VM made (JVMS 5.3.3).
pub struct Class {
    pub id: ClassId,
    pub name: String,
    /// Its defining loader (JVMS 5.3).
    pub loader: Loader,
    /// The class file; None for an array class, which has none.
    pub file: Option<ClassFile>,
    pub super_class: Option<ClassId>,
    /// Its direct superinterfaces, loaded with it (JVMS 5.3.5 step 3).
    pub interfaces: Vec<ClassId>,
    /// Every superinterface, direct or not, each once: for a class, its
    /// superclass's first. Each interface comes after its own supers.
    pub all_interfaces: Vec<ClassId>,
    pub methods: Vec<MethodRef>,
    /// The method invokevirtual selects for each vtable index; a
    /// subclass keeps its superclass's entries at the same indexes.
    /// Linking fills it in.
    pub(crate) vtable: OnceLock<Vec<MethodRef>>,
    /// For each interface the class implements, the method invokeinterface
    /// selects for each of that interface's methods. Linking fills it in.
    pub(crate) itable: OnceLock<Vec<Itable>>,
    /// Its nest host (JVMS 5.4.4), found the first time access control
    /// needs it, and why it is its own host if the NestHost attribute
    /// named another class that did not accept it.
    pub(crate) nest_host: OnceLock<(ClassId, Option<String>)>,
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
    pub(crate) statics: Cell<Ref>,
    /// For an array class, its element kind and component class.
    pub array: Option<Array>,
    pub(crate) state: Cell<State>,
    /// Its java.lang.Class object, made the first time it is asked for
    /// (mirror.rs); 0 until then.
    pub(crate) mirror: Cell<Ref>,
    /// For a hidden class (JEP 371), the name its own class file gives
    /// it: its constant pool refers to itself by that name, which no
    /// class loader knows (loader.rs).
    pub hidden: Option<String>,
    /// What made its initialization fail: an ExceptionInInitializerError
    /// that every later NoClassDefFoundError gives as its cause, as
    /// HotSpot's initialization error table does (0 for none).
    pub(crate) init_error: Cell<Ref>,
    /// The thread initializing it, as its index plus one (JVMS 5.5's
    /// "being initialized by thread T"); 0 when none is.
    pub(crate) init_thread: Cell<usize>,
    /// Resolved constant pool entries, indexed like the pool and filled
    /// the first time an instruction uses an entry (JVMS 5.4.3: once
    /// resolution succeeds, the same entry always resolves the same way).
    /// HotSpot keeps the same thing in its ConstantPoolCache.
    pub(crate) cache: Box<[OnceLock<Entry>]>,
    /// The method invokespecial selected, by pool index: apart from
    /// `cache`, because one Methodref can be the operand of both an
    /// invokevirtual and an invokespecial (`super.m()` and `x.m()` with
    /// `x` of the superclass's type), which select differently. HotSpot's
    /// cache entry has two bytecode slots for the same reason (chapter
    /// 16, a bug from chapter 6).
    pub(crate) special: Box<[OnceLock<MethodRef>]>,
    /// The name of its module (chapter 12): the module that has its
    /// package in its loader's package table, None for an unnamed one.
    pub module: Option<Arc<str>>,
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
    /// A field the VM added (`injected`): not in the class file, so no
    /// Java code names it, and reflection (chapter 12) leaves it out.
    pub injected: bool,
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
    /// `[LPoint;`, `[I` for `[[I`; None for primitives.
    pub component: Option<ClassId>,
}

/// One interface's part of a class's itable: the selected method for
/// each of the interface's own methods, in the order of
/// `Class::itable_methods`.
pub struct Itable {
    pub interface: ClassId,
    pub methods: Vec<MethodRef>,
}

/// What a constant pool entry resolved to.
#[derive(Clone)]
pub(crate) enum Entry {
    /// A method called directly: invokestatic, invokespecial, and
    /// invokevirtual or invokeinterface of a private method.
    Method(MethodRef),
    /// invokevirtual: the resolved method and its vtable index.
    Virtual(MethodRef, usize),
    /// invokeinterface: the resolved method, the interface the
    /// instruction names, and the method's index in its own interface's
    /// part of an itable (None for a private method, called directly).
    Interface(MethodRef, ClassId, Option<usize>),
    Class(ClassId),
    Field(FieldRef),
    /// What `ldc` pushes for a String or Class constant: the interned
    /// String, the Class object; for a MethodType, MethodHandle or
    /// dynamic constant, the object the JDK made (invoke.rs). A Cell,
    /// because a moving collector rewrites it (chapter 14).
    Ref(Cell<Ref>),
    /// invokevirtual of MethodHandle.invokeExact and its kind: the
    /// invoker the JDK linked the call to, and its appendix.
    Linked(crate::invoke::Linked),
}

/// A resolved field: where it is and what it holds. For a static field,
/// `class` is the class that declares it, whose block holds it.
#[derive(Clone, Copy)]
pub(crate) struct FieldRef {
    pub class: ClassId,
    pub offset: usize,
    pub kind: Kind,
    pub is_static: bool,
    /// ACC_VOLATILE (chapter 15): read and written with the ordering the
    /// Java memory model asks for (JLS 17.4).
    pub volatile: bool,
}

/// A method, ready to run.
pub struct Method {
    pub class: ClassId,
    /// Its class's defining loader.
    pub loader: Loader,
    pub class_name: Arc<str>,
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
    pub(crate) native: Option<Native>,
    /// Whether the native has been called yet, for `-Xtrace:natives`.
    pub(crate) native_used: Cell<bool>,
    /// The address of the C function a native method is bound to through
    /// JNI (chapter 12), 0 until it is bound.
    pub(crate) jni: Cell<usize>,
    /// Which slots hold references at each pc, for the collector
    /// (chapter 13), computed the first time a collection needs them.
    pub(crate) ref_maps: OnceLock<crate::gc::RefMaps>,
    /// Chapter 16: its call counts and its machine code (jit.rs).
    pub(crate) jit: crate::jit::MethodJit,
    /// Its exception table (JVMS 4.7.3): which handler catches what.
    pub handlers: Box<[Handler]>,
    /// Its LineNumberTable (JVMS 4.7.12), for stack traces.
    pub lines: Box<[LineNumber]>,
    /// Its LocalVariableTable (JVMS 4.7.13), if javac -g wrote one.
    pub locals: Box<[LocalVariable]>,
    /// For a method the VM made because a class inherits two default
    /// methods and neither is more specific: the message of the
    /// IncompatibleClassChangeError a call throws. (HotSpot makes the
    /// same kind of method and calls it an overpass.)
    pub conflict: Option<String>,
    /// For one of MethodHandle's signature polymorphic intrinsics
    /// (invokeBasic, linkToStatic...): which one. The VM makes such a
    /// method for each descriptor a call site uses (invoke.rs).
    pub(crate) intrinsic: Option<Intrinsic>,
    /// Left out of stack traces, as HotSpot leaves out methods marked
    /// `@Hidden` in java.base and the methods of hidden classes (its
    /// ShowHiddenFrames is off).
    pub hidden: bool,
    /// Marked `@CallerSensitive`: the method handle code treats it
    /// specially (MemberName's CALLER_SENSITIVE flag).
    pub caller_sensitive: bool,
}

/// MethodHandle's signature polymorphic methods that the VM implements
/// itself (JVMS 2.9.3; vmIntrinsics.hpp's _invokeBasic .. _linkToNative).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Intrinsic {
    InvokeBasic,
    LinkToVirtual,
    LinkToStatic,
    LinkToSpecial,
    LinkToInterface,
    LinkToNative,
}

impl Intrinsic {
    pub fn of(name: &str) -> Option<Intrinsic> {
        Some(match name {
            "invokeBasic" => Intrinsic::InvokeBasic,
            "linkToVirtual" => Intrinsic::LinkToVirtual,
            "linkToStatic" => Intrinsic::LinkToStatic,
            "linkToSpecial" => Intrinsic::LinkToSpecial,
            "linkToInterface" => Intrinsic::LinkToInterface,
            "linkToNative" => Intrinsic::LinkToNative,
            _ => return None,
        })
    }

    /// invokeBasic is an instance method; the linkTo* are static.
    pub fn is_static(self) -> bool {
        self != Intrinsic::InvokeBasic
    }
}

impl Method {
    /// A copy, for a hidden class's methods, which take its new name.
    fn duplicate(&self) -> Method {
        Method {
            class: self.class,
            loader: self.loader,
            class_name: self.class_name.clone(),
            name: self.name.clone(),
            descriptor: self.descriptor.clone(),
            access: self.access,
            max_stack: self.max_stack,
            max_locals: self.max_locals,
            code: self.code.clone(),
            arg_slots: self.arg_slots,
            ret_slots: self.ret_slots,
            native: self.native,
            native_used: self.native_used.clone(),
            jni: self.jni.clone(),
            ref_maps: OnceLock::new(),
            jit: Default::default(),
            handlers: self.handlers.clone(),
            lines: self.lines.clone(),
            locals: self.locals.clone(),
            conflict: self.conflict.clone(),
            intrinsic: self.intrinsic,
            hidden: self.hidden,
            caller_sensitive: self.caller_sensitive,
        }
    }

    pub fn is_static(&self) -> bool {
        self.access & access::STATIC != 0
    }

    /// ACC_SYNCHRONIZED: the method locks its receiver or class (JVMS
    /// 2.11.10).
    pub fn is_synchronized(&self) -> bool {
        self.access & 0x0020 != 0
    }

    pub fn is_native(&self) -> bool {
        self.access & access::NATIVE != 0
    }

    pub fn is_private(&self) -> bool {
        self.access & access::PRIVATE != 0
    }

    pub fn is_abstract(&self) -> bool {
        self.access & access::ABSTRACT != 0
    }

    /// An instance method that a subclass can override and invokevirtual
    /// can select: not static, not private, not a constructor.
    pub fn is_virtual(&self) -> bool {
        !self.is_static() && !self.is_private() && self.name != "<init>"
    }

    /// The run-time package (JVMS 5.3): the package name, the part of
    /// the class name before its last slash, and the defining loader.
    pub fn package(&self) -> (Loader, &str) {
        (self.loader, package(&self.class_name))
    }

    /// The method a class gets when it inherits two default methods for
    /// `name desc` and neither is more specific (JVMS 5.4.6): calling it
    /// throws IncompatibleClassChangeError with `msg`.
    pub fn conflict(c: &Class, name: &str, desc: &str, msg: String) -> Method {
        let d = descriptor::method(desc);
        Method {
            class: c.id,
            loader: c.loader,
            class_name: c.name.as_str().into(),
            name: name.to_string(),
            descriptor: desc.to_string(),
            access: access::PUBLIC | access::SYNTHETIC,
            max_stack: 0,
            max_locals: 0,
            code: Box::default(),
            arg_slots: d.as_ref().map_or(0, |d| d.param_slots()) + 1,
            ret_slots: d.and_then(|d| d.ret).map_or(0, |t| t.slots()),
            native: None,
            native_used: Cell::new(false),
            jni: Cell::new(0),
            ref_maps: OnceLock::new(),
            jit: Default::default(),
            handlers: Box::default(),
            lines: Box::default(),
            locals: Box::default(),
            conflict: Some(msg),
            intrinsic: None,
            hidden: false,
            caller_sensitive: false,
        }
    }

    /// The method a call of intrinsic `kind` with descriptor `desc`
    /// links to (HotSpot's SystemDictionary::find_method_handle_intrinsic):
    /// no code, just a name, a descriptor and what to do.
    pub fn intrinsic(
        mh: &Class,
        kind: Intrinsic,
        name: &str,
        desc: &str,
    ) -> Method {
        let d = descriptor::method(desc);
        let this = usize::from(!kind.is_static());
        let mut access = access::FINAL | access::NATIVE | 0x80; // VARARGS
        if kind.is_static() {
            access |= access::STATIC;
        }
        Method {
            class: mh.id,
            loader: mh.loader,
            class_name: mh.name.as_str().into(),
            name: name.to_string(),
            descriptor: desc.to_string(),
            access,
            max_stack: 0,
            max_locals: 0,
            code: Box::default(),
            arg_slots: d.as_ref().map_or(0, |d| d.param_slots()) + this,
            ret_slots: d.and_then(|d| d.ret).map_or(0, |t| t.slots()),
            native: None,
            native_used: Cell::new(false),
            jni: Cell::new(0),
            ref_maps: OnceLock::new(),
            jit: Default::default(),
            handlers: Box::default(),
            lines: Box::default(),
            locals: Box::default(),
            conflict: None,
            intrinsic: Some(kind),
            hidden: true,
            caller_sensitive: false,
        }
    }

    /// The source line of the instruction at `pc`: the entry of the
    /// LineNumberTable with the largest start at or before it, as
    /// HotSpot's Method::line_number_from_bci picks it.
    pub fn line(&self, pc: usize) -> Option<u16> {
        let mut best: Option<&LineNumber> = None;
        for l in self.lines.iter() {
            let start = usize::from(l.start_pc);
            if start == pc {
                return Some(l.line);
            }
            if start < pc && best.is_none_or(|b| l.start_pc >= b.start_pc) {
                best = Some(l);
            }
        }
        best.map(|l| l.line)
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

/// `p1/Base` is in package `p1`; `Base` in the unnamed package, "".
pub fn package(class: &str) -> &str {
    class.rfind('/').map_or("", |i| &class[..i])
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
    /// class table; its superclass and superinterfaces were loaded first
    /// (JVMS 5.3.5), `all_interfaces` lists every superinterface, and
    /// `super_end` is where the superclass's instance fields end.
    pub fn new(
        id: ClassId,
        file: ClassFile,
        loader: Loader,
        supers: (Option<ClassId>, Vec<ClassId>, Vec<ClassId>),
        super_end: usize,
    ) -> Result<Class, Abort> {
        let (super_class, interfaces, all_interfaces) = supers;
        let name = file.name().to_string();
        let class_name: Arc<str> = name.as_str().into();
        let methods = file
            .methods
            .iter()
            .map(|m| {
                method(&file, id, loader, &class_name, m)
                    .map(|m| &*Box::leak(Box::new(m)))
            })
            .collect::<Result<_, _>>()?;
        let extra = if loader == Loader::Boot {
            injected(&name)
        } else {
            &[]
        };
        let (fields, fields_end, static_size) = fields(&file, extra, super_end);
        let cache = (0..file.pool.count()).map(|_| OnceLock::new()).collect();
        let special = (0..file.pool.count()).map(|_| OnceLock::new()).collect();
        Ok(Class {
            id,
            name,
            loader,
            file: Some(file),
            super_class,
            interfaces,
            all_interfaces,
            methods,
            vtable: OnceLock::new(),
            itable: OnceLock::new(),
            nest_host: OnceLock::new(),
            fields,
            fields_end,
            instance_size: fields_end.next_multiple_of(8),
            static_size,
            statics: Cell::new(0),
            array: None,
            state: Cell::new(State::Loaded),
            mirror: Cell::new(0),
            hidden: None,
            init_error: Cell::new(0),
            init_thread: Cell::new(0),
            cache,
            special,
            module: (loader == Loader::Boot).then(|| "java.base".into()),
        })
    }

    /// Makes a class just built from its file hidden (JEP 371): it is
    /// named `name`, which no class file can spell, keeps the name its
    /// file gives it for its own constant pool, and its methods leave no
    /// frames in stack traces.
    pub fn into_hidden(mut self, name: String) -> Class {
        let original = std::mem::replace(&mut self.name, name);
        let class_name: Arc<str> = self.name.as_str().into();
        self.methods = std::mem::take(&mut self.methods)
            .into_iter()
            .map(|m| {
                let mut m = m.duplicate();
                m.class_name = class_name.clone();
                m.hidden = true;
                &*Box::leak(Box::new(m))
            })
            .collect();
        self.hidden = Some(original);
        self
    }

    /// An array class (JVMS 5.3.3): no file, no fields, no initializer.
    /// Its superclass is java.lang.Object, it implements Cloneable and
    /// Serializable (JLS 10.8), and its vtable is Object's.
    pub fn new_array(
        id: ClassId,
        name: &str,
        array: Array,
        loader: Loader,
        object: &Class,
        interfaces: Vec<ClassId>,
    ) -> Class {
        let vtable = OnceLock::new();
        let _ = vtable.set(object.vtable().to_vec());
        let itable = OnceLock::new();
        let _ = itable.set(Vec::new());
        Class {
            id,
            name: name.to_string(),
            loader,
            file: None,
            super_class: Some(object.id),
            all_interfaces: interfaces.clone(),
            interfaces,
            methods: Vec::new(),
            vtable,
            itable,
            nest_host: OnceLock::new(),
            fields: Vec::new(),
            fields_end: object::HEADER,
            instance_size: 0,
            static_size: 0,
            statics: Cell::new(0),
            array: Some(array),
            state: Cell::new(State::Initialized),
            mirror: Cell::new(0),
            hidden: None,
            init_error: Cell::new(0),
            init_thread: Cell::new(0),
            cache: Box::default(),
            special: Box::default(),
            module: Some("java.base".into()),
        }
    }

    /// The name its class file gives it: its name, except for a hidden
    /// class.
    pub fn file_name(&self) -> &str {
        self.hidden.as_deref().unwrap_or(&self.name)
    }

    /// Its vtable; empty until it is linked.
    pub fn vtable(&self) -> &[MethodRef] {
        self.vtable.get().map_or(&[], |v| v)
    }

    /// Its itable; empty until it is linked.
    pub fn itable(&self) -> &[Itable] {
        self.itable.get().map_or(&[], |v| v)
    }

    /// Its module's name, as HotSpot's messages give it; None for the
    /// unnamed module of its loader (the class path's classes).
    pub fn module(&self) -> Option<&str> {
        self.module.as_deref()
    }

    /// `Point is in unnamed module of loader 'app'`: HotSpot's
    /// Klass::class_in_module_of_loader, for error messages. `are` for the
    /// second half of a sentence about two classes.
    pub fn in_module_of_loader(&self, are: bool) -> String {
        let verb = if are { "are" } else { "is" };
        let module = match self.module() {
            Some(m) => format!("module {m}"),
            None => "unnamed module".to_string(),
        };
        let name = self.name.replace('/', ".");
        format!("{name} {verb} in {module} of loader {}", self.loader.name())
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

    pub fn is_abstract(&self) -> bool {
        self.access() & access::ABSTRACT != 0
    }

    /// Its run-time package (JVMS 5.3), as for Method::package.
    pub fn package(&self) -> (Loader, &str) {
        (self.loader, package(&self.name))
    }

    /// The methods an interface puts in an itable: its instance methods,
    /// abstract or default, but not private ones, which are called
    /// directly. A method's position here is its itable index.
    pub fn itable_methods(&self) -> impl Iterator<Item = &MethodRef> {
        self.methods.iter().filter(|m| m.is_virtual())
    }

    /// `abstract class`, `interface` or `class`, as HotSpot's messages
    /// call them.
    pub fn kind(&self) -> &'static str {
        if self.is_interface() {
            "interface"
        } else if self.is_abstract() {
            "abstract class"
        } else {
            "class"
        }
    }

    /// The field this class declares with this name and descriptor.
    pub fn field(&self, name: &str, desc: &str) -> Option<&Field> {
        self.fields
            .iter()
            .find(|f| f.name == name && f.descriptor == desc)
    }

    /// The method this class declares with this name and descriptor.
    pub fn method(&self, name: &str, desc: &str) -> Option<&MethodRef> {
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

    /// The name in its SourceFile attribute (JVMS 4.7.10), for traces.
    pub fn source_file(&self) -> Option<&str> {
        let file = self.file.as_ref()?;
        file.attributes.iter().find_map(|a| match a {
            Attribute::SourceFile(i) => file.pool.utf8(*i),
            _ => None,
        })
    }

    /// Whether constant pool entry `index` is an InterfaceMethodref.
    pub fn is_interface_ref(&self, index: u16) -> bool {
        let pool = self.pool();
        matches!(pool.get(index), Some(Constant::InterfaceMethodref { .. }))
    }

    /// The class its NestHost attribute names (JVMS 4.7.28), if any.
    pub fn nest_host_name(&self) -> Option<&str> {
        let file = self.file.as_ref()?;
        file.attributes.iter().find_map(|a| match a {
            Attribute::NestHost(i) => file.pool.class_name(*i),
            _ => None,
        })
    }

    /// Whether its NestMembers attribute (JVMS 4.7.29) lists `name`.
    pub fn lists_nest_member(&self, name: &str) -> bool {
        let Some(file) = self.file.as_ref() else {
            return false;
        };
        file.attributes.iter().any(|a| match a {
            Attribute::NestMembers(v) => {
                v.iter().any(|&i| file.pool.class_name(i) == Some(name))
            }
            _ => false,
        })
    }
}

/// The fields HotSpot adds to some of java.base's classes when it parses
/// them: the `*_INJECTED_FIELDS` lists of javaClasses.hpp, read at
/// jdk-21.0.13-ga, the lab's JDK. An `intptr` is a `long` on x86-64.
/// cortado uses `Class.klass`; the others are there so that the objects
/// have HotSpot's fields, and chapters 11 and 12 use some of them.
pub fn injected(class: &str) -> &'static [(&'static str, &'static str)] {
    const OBJ: &str = "Ljava/lang/Object;";
    match class {
        "java/lang/String" => &[("flags", "B")],
        "java/lang/Class" => &[
            ("klass", "J"),
            ("array_klass", "J"),
            ("oop_size", "I"),
            ("static_oop_field_count", "I"),
            ("protection_domain", OBJ),
            ("signers", OBJ),
            ("source_file", OBJ),
            ("init_lock", OBJ),
        ],
        "java/lang/Thread" => &[
            ("jvmti_thread_state", "J"),
            ("jvmti_VTMS_transition_disable_count", "I"),
            ("jvmti_is_in_VTMS_transition", "Z"),
            ("jfr_epoch", "S"),
        ],
        "java/lang/Module" => &[("module_entry", "J")],
        "java/lang/ClassLoader" => &[("loader_data", "J")],
        "java/lang/invoke/ResolvedMethodName" => {
            &[("vmholder", OBJ), ("vmtarget", "J")]
        }
        "java/lang/invoke/MemberName" => &[("vmindex", "J")],
        "java/lang/invoke/CallSite" => {
            &[("vmdependencies", "J"), ("last_cleanup", "J")]
        }
        "java/lang/StackFrameInfo" => &[("version", "S")],
        "java/lang/InternalError" => &[("during_unsafe_access", "Z")],
        _ => &[],
    }
}

/// Preparation's half of layout (JVMS 5.4.2): instance fields after the
/// superclass's, static fields in a block of their own, both placed by
/// object::layout; the injected fields are instance fields like the
/// others. Returns the fields, the end of the instance fields and the
/// size of the static block.
fn fields(
    file: &ClassFile,
    extra: &[(&str, &str)],
    super_end: usize,
) -> (Vec<Field>, usize, usize) {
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
                injected: false,
            }
        })
        .collect();
    for (name, desc) in extra {
        let kind = descriptor::field(desc).map_or(Kind::Int, |t| Kind::of(&t));
        fields.push(Field {
            name: name.to_string(),
            descriptor: desc.to_string(),
            access: access::PRIVATE,
            kind,
            offset: 0,
            constant: None,
            injected: true,
        });
    }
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
    loader: Loader,
    class_name: &Arc<str>,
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
    let attrs = code.map_or(&[][..], |c| &c.attributes[..]);
    let lines = attrs.iter().find_map(|a| match a {
        Attribute::LineNumberTable(v) => Some(v.clone().into()),
        _ => None,
    });
    let locals = attrs.iter().find_map(|a| match a {
        Attribute::LocalVariableTable(v) => Some(v.clone().into()),
        _ => None,
    });
    let native = if m.access & access::NATIVE != 0 {
        natives::lookup(class_name, &name, &descriptor)
    } else {
        None
    };
    // HotSpot honours these annotations only in privileged code: the
    // boot loader's classes (ClassFileParser::AnnotationCollector).
    let annotated = |what: &str| {
        loader == Loader::Boot
            && m.attributes.iter().any(|a| match a {
                Attribute::RuntimeVisibleAnnotations(v) => {
                    v.iter().any(|x| file.pool.utf8(x.type_index) == Some(what))
                }
                _ => false,
            })
    };
    let hidden = annotated("Ljdk/internal/vm/annotation/Hidden;")
        || annotated("Ljava/lang/invoke/LambdaForm$Hidden;");
    let caller_sensitive = annotated("Ljdk/internal/reflect/CallerSensitive;");
    Ok(Method {
        class,
        loader,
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
        native_used: Cell::new(false),
        jni: Cell::new(0),
        ref_maps: OnceLock::new(),
        jit: Default::default(),
        handlers: code.map_or(Box::default(), |c| c.handlers.clone().into()),
        lines: lines.unwrap_or_default(),
        locals: locals.unwrap_or_default(),
        conflict: None,
        intrinsic: None,
        hidden,
        caller_sensitive,
    })
}

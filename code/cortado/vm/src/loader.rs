//! Loading and linking (JVMS 5.3, 5.4): two class loaders, the boot
//! loader (lib/modules, through --patch-module first) and the application
//! loader (the class path), which asks the boot loader first; classes
//! made from class files, their superclasses and superinterfaces first;
//! array classes made by the VM; and linking, which prepares a class and
//! gives it a vtable and an itable.
use crate::abort::Abort;
use crate::class::{Array, Class, ClassId, Itable, Loader, MethodRef, State};
use crate::object::{self, Kind};
use crate::runtime::Vm;
use classfile::descriptor::{self, FieldType};
use classfile::{ClassFile, access};
use std::time::{Duration, Instant};

fn icce(msg: String) -> Abort {
    Abort::exception("java.lang.IncompatibleClassChangeError", msg)
}

/// The class file in `bytes`, or the ClassFormatError it is.
fn parse(bytes: &[u8], name: &str) -> Result<ClassFile, Abort> {
    ClassFile::parse(bytes).map_err(|e| {
        let msg = format!("{e} in class file {name}");
        Abort::exception("java.lang.ClassFormatError", msg)
    })
}

/// The slots of a stack for a program loader's loadClass: 64K, enough
/// for URLClassLoader's few dozen frames; the JDK's own frames for a
/// Java thread get chapter 4's million.
const SPARE_SLOTS: usize = 1 << 16;

/// JVMS 5.3: no loader found the class. HotSpot names it in the internal
/// form, `pkg/Gone`; when one of the JDK's Java class loaders looked (the
/// platform and application loaders), the ClassNotFoundException it
/// threw, `pkg.Gone`, is the cause (SystemDictionary's
/// handle_resolution_exception). Chapter 19's MissingClass found that
/// cortado said `pkg.Gone` with no cause.
fn not_found(name: &str, loader: Loader) -> Abort {
    let mut e = Abort::exception("java.lang.NoClassDefFoundError", name);
    if loader != Loader::Boot {
        let n = name.replace('/', ".");
        let cnfe = Abort::exception("java.lang.ClassNotFoundException", n);
        e.cause = Some(Box::new(cnfe));
    }
    e
}

impl Vm {
    /// Loads a class the way the class path's loader does: the launcher's
    /// main class and the tests' classes.
    pub fn load(&mut self, name: &str) -> Result<ClassId, Abort> {
        self.load_with(Loader::App, name)
    }

    /// Whether a class file for `name` is on the class path or in
    /// java.base: what the launcher checks before LauncherHelper loads
    /// the main class.
    pub fn can_find(&self, name: &str) -> bool {
        self.class_path.find(name).is_some()
            || self
                .boot
                .find(name, Some("java.base"))
                .is_ok_and(|f| f.is_some())
    }

    /// Loads `name` (`java/lang/String`, `[I`) with `loader` as the
    /// initiating loader (JVMS 5.3), or returns the class it already
    /// loaded under that name.
    pub(crate) fn load_with(
        &mut self,
        loader: Loader,
        name: &str,
    ) -> Result<ClassId, Abort> {
        if let Some(id) = self.lookup(loader, name) {
            return Ok(id);
        }
        if name.starts_with('[') {
            return self.array_class(loader, name);
        }
        if let Loader::Program(_) = loader {
            return self.load_by_program(loader, name);
        }
        // The JDK's application loader delegates to its parent (through
        // the platform loader, which cortado does not have) before it
        // looks at the class path: java.base cannot be replaced from there.
        let boot = (Loader::Boot, name.to_string());
        let found = self.by_name.lock().unwrap().get(&boot).copied();
        let id = match found {
            Some(id) => Some(id),
            None => {
                let pkg = crate::class::package(name);
                let module = self.mods().boot_module_of(pkg);
                match self.boot.find(name, module.as_deref())? {
                    Some((b, source)) => {
                        Some(self.define(Loader::Boot, name, &b, &source)?)
                    }
                    None => None,
                }
            }
        };
        if let Some(id) = id {
            self.record(loader, name, id);
            return Ok(id);
        }
        if loader == Loader::Boot {
            return Err(not_found(name, loader));
        }
        // Then the platform loader's modules (chapter 12): what the JDK's
        // BuiltinClassLoader does for a package of a module it was given.
        let platform = (Loader::Platform, name.to_string());
        let found = self.by_name.lock().unwrap().get(&platform).copied();
        if let Some(id) = found {
            self.record(loader, name, id);
            return Ok(id);
        }
        let pkg = crate::class::package(name);
        if let Some(m) = self.platform_module_of(pkg) {
            let found = self.boot.find(name, Some(&m))?;
            if let Some((b, source)) = found {
                let id = self.define(Loader::Platform, name, &b, &source)?;
                self.record(loader, name, id);
                return Ok(id);
            }
        }
        if loader == Loader::Platform {
            return Err(not_found(name, loader));
        }
        let (bytes, source) = self
            .class_path
            .find(name)
            .ok_or_else(|| not_found(name, loader))?;
        let id = self.define(Loader::App, name, &bytes, &source)?;
        // For its ProtectionDomain, made when Java asks (chapter 20).
        self.app_sources.lock().unwrap().insert(id, source);
        Ok(id)
    }

    /// JVMS 5.3.2: a class whose initiating loader is a loader of the
    /// program's own is what that loader's `loadClass(String)` returns,
    /// in Java (HotSpot: SystemDictionary::load_instance_class_impl). The
    /// resolution code that asks has no thread's frames at hand, so
    /// loadClass runs on a stack of its own; Java code that Rust calls
    /// never meets a collection (chapters 13 and 15), so the collector
    /// need not know that stack. The answer is recorded under this
    /// loader, which then has the class as an initiating loader.
    fn load_by_program(
        &mut self,
        loader: Loader,
        name: &str,
    ) -> Result<ClassId, Abort> {
        let o = self.loader_object(loader);
        let s = self.new_string(&name.replace('/', "."))?;
        let d = "(Ljava/lang/String;)Ljava/lang/Class;";
        let mut t = self
            .spare_stacks
            .pop()
            .unwrap_or_else(|| crate::interp::Thread::new(SPARE_SLOTS));
        let r = self.call_virtual(&mut t, o, "loadClass", d, &[u64::from(s)]);
        t.frames.clear();
        self.spare_stacks.push(t);
        // A ClassNotFoundException becomes the NoClassDefFoundError of
        // the instruction that resolves, with the name as the class file
        // writes it and a ClassNotFoundException as its cause, as for the
        // application loader (chapter 19's not_found).
        let cnfe = "java/lang/ClassNotFoundException";
        let ncdfe = || not_found(name, loader);
        let mirror = match r {
            Ok(m) => m as crate::heap::Ref,
            Err(e) => match e.kind {
                crate::abort::Kind::Thrown(x)
                    if self.classes[self.class_id_of(x)].name == cnfe =>
                {
                    return Err(ncdfe());
                }
                _ => return Err(e),
            },
        };
        let Some(id) = self.class_of_mirror(mirror) else {
            return Err(ncdfe());
        };
        // JVMS 5.3.2: the loader must return a class of that name.
        if self.classes[id].name != name {
            let e = format!(
                "loader {} returned class {} for {}",
                loader.name(),
                self.classes[id].name.replace('/', "."),
                name.replace('/', ".")
            );
            return Err(Abort::exception("java.lang.LinkageError", e));
        }
        self.record(loader, name, id);
        Ok(id)
    }

    /// JVMS 5.3.5: derive a class from its bytes. Its superclass and
    /// superinterfaces are loaded first, by the same loader; a class that
    /// is (indirectly) its own superclass is a ClassCircularityError.
    fn define(
        &mut self,
        loader: Loader,
        name: &str,
        bytes: &[u8],
        source: &str,
    ) -> Result<ClassId, Abort> {
        let file = parse(bytes, name)?;
        if file.name() != name {
            let msg = format!("{name} (wrong name: {})", file.name());
            return Err(Abort::exception(
                "java.lang.NoClassDefFoundError",
                msg,
            ));
        }
        let key = (loader, name.to_string());
        if self.loading.contains(&key) {
            let e = "java.lang.ClassCircularityError";
            return Err(Abort::exception(e, name.replace('/', ".")));
        }
        self.loading.push(key);
        let supers = self.load_supers(loader, &file);
        self.loading.pop();
        let supers = supers?;
        let pkg = crate::class::package(name);
        let module = match loader {
            Loader::Boot => self.mods().boot_module_of(pkg),
            Loader::Platform => self.platform_module_of(pkg),
            Loader::App | Loader::Program(_) => None,
        };
        // Chapter 15: another thread may have defined the class while
        // this one loaded its supers. The class table and the names
        // change under the loader lock, and no Java code runs under it.
        let shared = self.shared.clone();
        let _lock = shared.loader_lock.lock();
        if let Some(id) = self.lookup(loader, name) {
            return Ok(id);
        }
        let mut class = self.make_class(loader, file, supers)?;
        class.module = module;
        // The class goes into the table before its name is recorded:
        // `lookup` takes no loader lock, so a thread that finds the name
        // must find the class (chapter 16, a race in chapter 15's code).
        let id = self.add_class(class, source);
        self.record(loader, name, id);
        Ok(id)
    }

    /// The class `loader` has under `name`, if any.
    pub(crate) fn lookup(&self, loader: Loader, name: &str) -> Option<ClassId> {
        let names = self.by_name.lock().expect("class names");
        names.get(&(loader, name.to_string())).copied()
    }

    /// Records `id` as `loader`'s class `name` (JVMS 5.3: `loader` is an
    /// initiating loader of it).
    fn record(&self, loader: Loader, name: &str, id: ClassId) {
        let mut names = self.by_name.lock().expect("class names");
        names.insert((loader, name.to_string()), id);
    }

    /// The class of a parsed file whose supers are loaded.
    fn make_class(
        &mut self,
        loader: Loader,
        file: ClassFile,
        supers: (Option<ClassId>, Vec<ClassId>),
    ) -> Result<Class, Abort> {
        let (super_class, interfaces) = supers;
        self.check_final(&file, loader, super_class)?;
        let mut all = match super_class {
            Some(s) => self.classes[s].all_interfaces.clone(),
            None => Vec::new(),
        };
        for &i in &interfaces {
            let supers = &self.classes[i].all_interfaces;
            for &j in supers.iter().chain([i].iter()) {
                if !all.contains(&j) {
                    all.push(j);
                }
            }
        }
        let super_end =
            super_class.map_or(object::HEADER, |s| self.classes[s].fields_end);
        let id = self.classes.len();
        let supers = (super_class, interfaces, all);
        Class::new(id, file, loader, supers, super_end)
    }

    fn add_class(&mut self, class: Class, source: &str) -> ClassId {
        let id = class.id;
        if self.trace.class {
            let n = class.name.replace('/', ".").replace('+', "/");
            eprintln!("[class,load] {n} source: {source}");
        }
        self.classes.push(Box::leak(Box::new(class)));
        if self.trace.layout {
            self.print_layout(id);
        }
        id
    }

    /// A hidden class (JEP 371), as Lookup.defineHiddenClass asks for it
    /// through ClassLoader.defineClass0 (HotSpot's
    /// jvm_lookup_define_class): defined by the loader of the lookup
    /// class, in no loader's table, so no name finds it, and named
    /// `Name/0x...` after its index. A nestmate joins the lookup class's
    /// nest, which lets it call the private methods javac makes for
    /// lambda bodies. Inside the VM the name is `Name+0x...`, as in
    /// HotSpot, so that the package is still the part before the last
    /// slash.
    pub(crate) fn define_hidden(
        &mut self,
        lookup: ClassId,
        bytes: &[u8],
        nestmate: bool,
    ) -> Result<ClassId, Abort> {
        let loader = self.classes[lookup].loader;
        let file = parse(bytes, "a hidden class")?;
        let supers = self.load_supers(loader, &file)?;
        // The nest host first: finding it may load it, and make_class
        // gives the new class the next index in the class table, which
        // a class loaded in between would take (found by chapter 20's work
        // with java.base's StreamSpliterators).
        let host = nestmate.then(|| self.nest_host(lookup));
        let original = file.name().to_string();
        let shared = self.shared.clone();
        let _lock = shared.loader_lock.lock();
        let class = self.make_class(loader, file, supers)?;
        let name = format!("{original}+0x{:016x}", class.id);
        let class = class.into_hidden(name);
        let source = match host {
            Some(host) => {
                let _ = class.nest_host.set((host, None));
                self.classes[host].name.replace('/', ".")
            }
            None => "__JVM_LookupDefineClass__".to_string(),
        };
        Ok(self.add_class(class, &source))
    }

    /// Lookup.defineClass: an ordinary class, defined by the lookup
    /// class's loader.
    pub(crate) fn define_by_lookup(
        &mut self,
        lookup: ClassId,
        name: &str,
        bytes: &[u8],
    ) -> Result<ClassId, Abort> {
        let loader = self.classes[lookup].loader;
        if self.lookup(loader, name).is_some() {
            let n = name.replace('/', ".");
            let e = format!("duplicate class definition: {n}");
            return Err(Abort::exception("java.lang.LinkageError", e));
        }
        self.define(loader, name, bytes, "__JVM_LookupDefineClass__")
    }

    /// ClassLoader.defineClass1: a class the JDK's own loader code read
    /// (the class path, through URLClassPath) and hands to the VM to
    /// define, as SystemDictionary::resolve_from_stream does.
    pub(crate) fn define_by_loader(
        &mut self,
        loader: Loader,
        name: Option<&str>,
        bytes: &[u8],
        source: &str,
    ) -> Result<ClassId, Abort> {
        let name = match name {
            Some(n) => n.to_string(),
            None => parse(bytes, "a class")?.name().to_string(),
        };
        if let Some(id) = self.lookup(loader, &name) {
            let c = &self.classes[id];
            let n = name.replace('/', ".");
            let msg = format!(
                "loader {} attempted duplicate class definition for {n}. \
                 ({})",
                loader.name(),
                c.in_module_of_loader(false)
            );
            return Err(Abort::exception("java.lang.LinkageError", msg));
        }
        self.define(loader, &name, bytes, source)
    }

    /// Resolves a class name that the constant pool of class `from`
    /// mentions (JVMS 5.4.3.1): with `from`'s defining loader, except
    /// that a hidden class's own name means the hidden class itself.
    pub(crate) fn load_from(
        &mut self,
        from: &Class,
        name: &str,
    ) -> Result<ClassId, Abort> {
        if from.hidden.as_deref() == Some(name) {
            return Ok(from.id);
        }
        self.load_with(from.loader, name)
    }

    /// JVMS 5.3.5 step 3: the superclass, which must not be an interface,
    /// and the direct superinterfaces, which must be interfaces.
    fn load_supers(
        &mut self,
        loader: Loader,
        file: &ClassFile,
    ) -> Result<(Option<ClassId>, Vec<ClassId>), Abort> {
        let me = file.name().replace('/', ".");
        let super_class = match file.super_name() {
            None => None,
            Some(s) => Some(self.load_with(loader, s)?),
        };
        if let Some(s) = super_class.filter(|&s| self.classes[s].is_interface())
        {
            let s = self.classes[s].name.replace('/', ".");
            let msg = format!("class {me} has interface {s} as super class");
            return Err(icce(msg));
        }
        let mut interfaces = Vec::new();
        for &i in &file.interfaces {
            let iname = file.pool.class_name(i).unwrap_or("");
            let id = self.load_with(loader, iname)?;
            if !self.classes[id].is_interface() {
                let i = iname.replace('/', ".");
                let msg = format!(
                    "class {me} can not implement {i}, because it is not \
                     an interface"
                );
                return Err(icce(msg));
            }
            interfaces.push(id);
        }
        Ok((super_class, interfaces))
    }

    /// Two of JVMS 4.10's checks outside the code, which HotSpot makes
    /// while it loads a class (ClassFileParser::check_super_class_access,
    /// check_final_method_override): a final class has no subclasses, and
    /// a final method is overridden nowhere it can be seen from.
    fn check_final(
        &self,
        file: &ClassFile,
        loader: Loader,
        super_class: Option<ClassId>,
    ) -> Result<(), Abort> {
        let me = file.name().replace('/', ".");
        let Some(s) = super_class else { return Ok(()) };
        if self.classes[s].access() & access::FINAL != 0 {
            let s = self.classes[s].name.replace('/', ".");
            let msg = format!("class {me} cannot inherit from final class {s}");
            return Err(icce(msg));
        }
        let package = crate::class::package(file.name());
        for m in &file.methods {
            let name = file.pool.utf8(m.name).unwrap_or("");
            let desc = file.pool.utf8(m.descriptor).unwrap_or("");
            let skip = access::PRIVATE | access::STATIC;
            if m.access & skip != 0 || name == "<init>" {
                continue;
            }
            let Some(sm) = self.find_method(s, name, desc) else {
                continue;
            };
            let seen = sm.access & (access::PUBLIC | access::PROTECTED) != 0
                || sm.package() == (loader, package);
            if sm.access & access::FINAL != 0 && sm.access & skip == 0 && seen {
                let msg = format!(
                    "class {me} overrides final method {}.{name}{desc}",
                    sm.class_name.replace('/', ".")
                );
                return Err(icce(msg));
            }
        }
        Ok(())
    }

    /// JVMS 5.3.3: the VM creates array classes itself, from their names
    /// (`[I`, `[[I`, `[LPoint;`), after loading the component class with
    /// the same initiating loader. The array class belongs to the
    /// component's defining loader, the boot loader for primitives.
    pub fn array_class(
        &mut self,
        loader: Loader,
        name: &str,
    ) -> Result<ClassId, Abort> {
        if let Some(id) = self.lookup(loader, name) {
            return Ok(id);
        }
        let Some(FieldType::Array(inner)) = descriptor::field(name) else {
            let e = format!("{name} is not an array type");
            return Err(Abort::exception("java.lang.NoClassDefFoundError", e));
        };
        let component = match *inner {
            FieldType::Object(ref c) => Some(self.load_with(loader, c)?),
            FieldType::Array(_) => Some(self.load_with(loader, &name[1..])?),
            _ => None,
        };
        let defining =
            component.map_or(Loader::Boot, |c| self.classes[c].loader);
        if let Some(id) = self.lookup(defining, name) {
            self.record(loader, name, id);
            return Ok(id);
        }
        let object = self.load_with(Loader::Boot, "java/lang/Object")?;
        self.link(object)?;
        let interfaces = vec![
            self.load_with(Loader::Boot, "java/lang/Cloneable")?,
            self.load_with(Loader::Boot, "java/io/Serializable")?,
        ];
        let shared = self.shared.clone();
        let _lock = shared.loader_lock.lock();
        if let Some(id) = self.lookup(defining, name) {
            self.record(loader, name, id);
            return Ok(id);
        }
        let array = Array {
            elem: Kind::of(&inner),
            component,
        };
        let id = self.classes.len();
        let o = &self.classes[object];
        let mut c = Class::new_array(id, name, array, defining, o, interfaces);
        c.module = component.and_then(|e| self.classes[e].module.clone());
        if component.is_none() {
            c.module = Some("java.base".into());
        }
        // In the table first, then the names, as in `define`.
        self.classes.push(Box::leak(Box::new(c)));
        self.record(defining, name, id);
        self.record(loader, name, id);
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

    /// JVMS 5.4: link a loaded class, its superclass and superinterfaces
    /// first. Verification (5.4.1) checks its code, preparation (5.4.2)
    /// allocates its static fields, zeroed; and
    /// cortado selects every method a call can reach here, into the
    /// vtable and itable (chapter 6), as HotSpot does when it links.
    pub(crate) fn link(&mut self, id: ClassId) -> Result<(), Abort> {
        let c = self.classes[id];
        if c.state.get() != State::Loaded {
            return Ok(());
        }
        if let Some(s) = c.super_class {
            self.link(s)?;
        }
        for &i in &c.interfaces {
            self.link(i)?;
        }
        // JVMS 5.4.1, chapter 9: verification, for the loaders -Xverify
        // names. A class that fails stays loaded, not linked.
        let verify = match c.loader {
            Loader::Boot => self.verify.local,
            Loader::App | Loader::Platform | Loader::Program(_) => {
                self.verify.remote
            }
        };
        if verify {
            self.verify(id)?;
        }
        // Chapter 15: one thread prepares the class; another that got
        // here at the same time finds it linked.
        let shared = self.shared.clone();
        let _lock = shared.loader_lock.lock();
        if c.state.get() != State::Loaded {
            return Ok(());
        }
        if c.static_size > 0 {
            // Chapter 13: a header, so that the collector's walk over the
            // heap can step over the block; the fields start after it.
            // Chapter 14: in the old generation, which never moves, since
            // Unsafe hands out the block's address (staticFieldBase).
            let size = c.static_size + 8;
            let r = self.allocate_old(size)?;
            let size = size.next_multiple_of(8) as u32;
            self.heap.put::<u32>(r, object::MARK, size);
            self.heap.put::<u32>(r, object::CLASS, crate::heap::STATICS);
            c.statics.set(r + 8);
        }
        let (vtable, itable) = self.tables(c);
        let _ = c.vtable.set(vtable);
        let _ = c.itable.set(itable);
        c.state.set(State::Linked);
        if self.trace.vtable {
            self.print_tables(id);
        }
        // Chapter 17: a new class may break a class hierarchy assumption
        // of optimized code (opt.rs).
        self.opt_class_linked(id);
        Ok(())
    }

    /// The vtable and itable of `c`, whose superclass and superinterfaces
    /// are linked.
    fn tables(&self, c: &Class) -> (Vec<MethodRef>, Vec<Itable>) {
        if c.is_interface() {
            return (Vec::new(), Vec::new());
        }
        let vtable = self.vtable(c);
        let itable = c
            .all_interfaces
            .iter()
            .map(|&i| Itable {
                interface: i,
                methods: self.classes[i]
                    .itable_methods()
                    .map(|im| self.select(c, &vtable, im))
                    .collect(),
            })
            .collect();
        (vtable, itable)
    }

    /// `-Xload:FILE`: loads every class named in `names`, in order, with
    /// the class path's loader (so java.base's come from the boot loader),
    /// then links them all; no code runs. Returns how many loaded and
    /// linked, and how long the loading took; prints what failed.
    pub fn load_all(&mut self, names: &[String]) -> (usize, usize, Duration) {
        let start = Instant::now();
        let mut ids = Vec::new();
        for n in names {
            match self.load(&n.replace('.', "/")) {
                Ok(id) => ids.push(id),
                Err(e) => eprintln!("cortado: {n}: {e}"),
            }
        }
        let load_time = start.elapsed();
        let mut linked = 0;
        for &id in &ids {
            match self.link(id) {
                Ok(()) => linked += 1,
                Err(e) => eprintln!("cortado: {}: {e}", self.classes[id].name),
            }
        }
        (ids.len(), linked, load_time)
    }

    /// Chapter 19's verifier fuzzer: defines the class in `bytes` with
    /// the application loader, whatever its name, and links it, which
    /// verifies it. Then the loader goes back to the class it had under
    /// that name, if any, so that the classes loaded before and after
    /// see the class path's version, as with a fresh ClassLoader in
    /// HotSpot.
    pub fn define_and_link(&mut self, bytes: &[u8]) -> Result<ClassId, Abort> {
        let name = parse(bytes, "")?.name().to_string();
        let key = (Loader::App, name);
        let before = self.by_name.lock().expect("names").remove(&key);
        let id = self.define(Loader::App, &key.1, bytes, "fuzz");
        let r = id.and_then(|id| self.link(id).map(|()| id));
        let mut names = self.by_name.lock().expect("names");
        match before {
            Some(old) => names.insert(key, old),
            None => names.remove(&key),
        };
        r
    }

    /// How many classes the VM has, array classes included.
    pub fn class_count(&self) -> usize {
        self.classes.len()
    }
}

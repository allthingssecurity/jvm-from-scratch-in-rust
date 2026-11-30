//! Loading and linking (JVMS 5.3, 5.4): two class loaders, the boot
//! loader (lib/modules, through --patch-module first) and the application
//! loader (the class path), which asks the boot loader first; classes
//! made from class files, their superclasses and superinterfaces first;
//! array classes made by the VM; and linking, which prepares a class and
//! gives it a vtable and an itable.
use crate::abort::Abort;
use crate::class::{Array, Class, ClassId, Itable, Loader, Method, State};
use crate::object::{self, Kind};
use crate::runtime::{Vm, out_of_memory};
use classfile::descriptor::{self, FieldType};
use classfile::{ClassFile, access};
use std::rc::Rc;
use std::time::{Duration, Instant};

fn icce(msg: String) -> Abort {
    Abort::exception("java.lang.IncompatibleClassChangeError", msg)
}

fn not_found(name: &str) -> Abort {
    let n = name.replace('/', ".");
    Abort::exception("java.lang.NoClassDefFoundError", n)
}

impl Vm {
    /// Loads a class the way the class path's loader does: the launcher's
    /// main class and the tests' classes.
    pub fn load(&mut self, name: &str) -> Result<ClassId, Abort> {
        self.load_with(Loader::App, name)
    }

    /// Loads `name` (`java/lang/String`, `[I`) with `loader` as the
    /// initiating loader (JVMS 5.3), or returns the class it already
    /// loaded under that name.
    pub(crate) fn load_with(
        &mut self,
        loader: Loader,
        name: &str,
    ) -> Result<ClassId, Abort> {
        if let Some(&id) = self.by_name.get(&(loader, name.to_string())) {
            return Ok(id);
        }
        if name.starts_with('[') {
            return self.array_class(loader, name);
        }
        // The JDK's application loader delegates to its parent (through
        // the platform loader, which cortado does not have) before it
        // looks at the class path: java.base cannot be replaced from there.
        let boot = (Loader::Boot, name.to_string());
        let id = match self.by_name.get(&boot) {
            Some(&id) => Some(id),
            None => match self.boot.find(name)? {
                Some((b, source)) => {
                    Some(self.define(Loader::Boot, name, &b, &source)?)
                }
                None => None,
            },
        };
        if let Some(id) = id {
            self.by_name.insert((loader, name.to_string()), id);
            return Ok(id);
        }
        if loader == Loader::Boot {
            return Err(not_found(name));
        }
        let (bytes, source) =
            self.class_path.find(name).ok_or_else(|| not_found(name))?;
        self.define(Loader::App, name, &bytes, &source)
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
        let file = ClassFile::parse(bytes).map_err(|e| {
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
        let key = (loader, name.to_string());
        if self.loading.contains(&key) {
            let e = "java.lang.ClassCircularityError";
            return Err(Abort::exception(e, name.replace('/', ".")));
        }
        self.loading.push(key);
        let supers = self.load_supers(loader, &file);
        self.loading.pop();
        let (super_class, interfaces) = supers?;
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
        let class = Class::new(id, file, loader, supers, super_end)?;
        if self.trace.class {
            let n = name.replace('/', ".");
            eprintln!("[class,load] {n} source: {source}");
        }
        self.by_name.insert((loader, name.to_string()), id);
        self.classes.push(Rc::new(class));
        if self.trace.layout {
            self.print_layout(id);
        }
        if name == "java/lang/Throwable" {
            self.find_throwable_fields(id);
        }
        Ok(id)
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
        if let Some(&id) = self.by_name.get(&(loader, name.to_string())) {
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
        if let Some(&id) = self.by_name.get(&(defining, name.to_string())) {
            self.by_name.insert((loader, name.to_string()), id);
            return Ok(id);
        }
        let object = self.load_with(Loader::Boot, "java/lang/Object")?;
        self.link(object)?;
        let interfaces = vec![
            self.load_with(Loader::Boot, "java/lang/Cloneable")?,
            self.load_with(Loader::Boot, "java/io/Serializable")?,
        ];
        let array = Array {
            elem: Kind::of(&inner),
            component,
        };
        let id = self.classes.len();
        let o = &self.classes[object];
        let c = Class::new_array(id, name, array, defining, o, interfaces);
        self.by_name.insert((defining, name.to_string()), id);
        self.by_name.insert((loader, name.to_string()), id);
        self.classes.push(Rc::new(c));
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
        let c = self.classes[id].clone();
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
            Loader::App => self.verify.remote,
        };
        if verify {
            self.verify(id)?;
        }
        if c.static_size > 0 {
            let r = self.heap.alloc(c.static_size).ok_or_else(out_of_memory)?;
            c.statics.set(r);
        }
        let (vtable, itable) = self.tables(&c);
        let _ = c.vtable.set(vtable);
        let _ = c.itable.set(itable);
        c.state.set(State::Linked);
        if self.trace.vtable {
            self.print_tables(id);
        }
        Ok(())
    }

    /// The vtable and itable of `c`, whose superclass and superinterfaces
    /// are linked.
    fn tables(&self, c: &Class) -> (Vec<Rc<Method>>, Vec<Itable>) {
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

    /// How many classes the VM has, array classes included.
    pub fn class_count(&self) -> usize {
        self.classes.len()
    }
}

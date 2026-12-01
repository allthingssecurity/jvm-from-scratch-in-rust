//! The module graph (JVMS 5.3.6), as `System.initPhase2` builds it.
//!
//! The JDK decides the boot layer in Java (ModuleBootstrap.boot): which
//! modules there are, which loader each belongs to, what each reads and
//! exports. It tells the VM through five natives of java.lang.Module, and
//! the VM keeps what it needs for two jobs: finding the module of a
//! package, so that the boot loader can look in the right part of
//! lib/modules and every Class object gets its Module; and access control
//! across modules (JVMS 5.4.4), with HotSpot's messages. HotSpot keeps the
//! same in its ModuleEntryTable and PackageEntryTable (moduleEntry.cpp,
//! packageEntry.cpp, modules.cpp).
use crate::abort::Abort;
use crate::class::{Class, ClassId, Loader};
use crate::heap::Ref;
use crate::mirror::CLASS;
use crate::runtime::Vm;
use std::collections::HashMap;
use std::sync::Arc;

pub(crate) const MODULE: &str = "java/lang/Module";

/// One named module.
#[derive(Clone)]
pub(crate) struct ModuleEntry {
    pub object: Ref,
    pub name: Arc<str>,
    pub open: bool,
    /// The named modules it reads, besides itself and java.base.
    pub reads: Vec<Ref>,
    pub reads_all_unnamed: bool,
    /// Its packages (internal form) and whom each is exported to.
    pub exports: HashMap<String, Exports>,
}

/// Whom a package is exported to (Module.addExports0 and friends).
#[derive(Default, Clone)]
pub(crate) struct Exports {
    pub all: bool,
    pub all_unnamed: bool,
    pub to: Vec<Ref>,
}

/// Every module defined so far, and each loader's packages.
#[derive(Default)]
pub(crate) struct Modules {
    pub entries: Vec<ModuleEntry>,
    pub by_object: HashMap<Ref, usize>,
    /// (loader object, package) to the module that has the package.
    pub packages: HashMap<(Ref, String), usize>,
    /// The boot loader's unnamed module (BootLoader's static initializer
    /// hands it over).
    pub boot_unnamed: Ref,
    /// java.base's Module object, once initPhase2 has defined it.
    pub java_base: Ref,
}

impl Modules {
    /// Calls `f` with every reference the module graph keeps, which it
    /// may rewrite (a moving collector, chapter 14). The tables keyed by
    /// an object are made again with the new keys.
    pub fn each_ref(&mut self, f: &mut dyn FnMut(&mut Ref)) {
        for m in &mut self.entries {
            f(&mut m.object);
            m.reads.iter_mut().for_each(&mut *f);
            for x in m.exports.values_mut() {
                x.to.iter_mut().for_each(&mut *f);
            }
        }
        f(&mut self.boot_unnamed);
        f(&mut self.java_base);
        let by_object = std::mem::take(&mut self.by_object);
        for (mut k, v) in by_object {
            f(&mut k);
            self.by_object.insert(k, v);
        }
        let packages = std::mem::take(&mut self.packages);
        for ((mut k, p), v) in packages {
            if k != 0 {
                f(&mut k);
            }
            self.packages.insert((k, p), v);
        }
    }

    /// The module of the boot loader's package `pkg`: java.base until
    /// the module graph exists (HotSpot looks only there too), then
    /// whichever boot module has it; None if none has.
    pub fn boot_module_of(&self, pkg: &str) -> Option<Arc<str>> {
        if self.java_base == 0 {
            return Some("java.base".into());
        }
        let &i = self.packages.get(&(0, pkg.to_string()))?;
        Some(self.entries[i].name.clone())
    }
}

impl Vm {
    /// The Java object of a class loader: null for the boot loader, the
    /// JDK's AppClassLoader for the class path's classes.
    pub(crate) fn loader_object(&self, l: Loader) -> Ref {
        match l {
            Loader::Boot => 0,
            Loader::Platform => self.loaders_static("PLATFORM_LOADER"),
            Loader::App => self.app_loader_object(),
            Loader::Program(i) => {
                self.program_loaders.lock().unwrap()[i as usize]
            }
        }
    }

    /// The platform loader's module that has package `pkg`, if any.
    pub(crate) fn platform_module_of(&self, pkg: &str) -> Option<Arc<str>> {
        let p = self.loaders_static("PLATFORM_LOADER");
        if p == 0 {
            return None;
        }
        let m = self.mods();
        let &i = m.packages.get(&(p, pkg.to_string()))?;
        Some(m.entries[i].name.clone())
    }

    /// ClassLoaders.APP_LOADER, once ClassLoaders is initialized (during
    /// initPhase2); 0 before.
    pub(crate) fn app_loader_object(&self) -> Ref {
        self.loaders_static("APP_LOADER")
    }

    /// A static reference field of ClassLoaders, 0 until it is set.
    fn loaders_static(&self, field: &str) -> Ref {
        let key = (Loader::Boot, LOADERS.to_string());
        let id = self.by_name.lock().unwrap().get(&key).copied();
        let Some(id) = id else {
            return 0;
        };
        match self.static_field(id, field) {
            Some((block, off, _)) if block != 0 => {
                self.heap.get::<u32>(block, off)
            }
            _ => 0,
        }
    }

    /// Which loader a class loader object stands for: null is the boot
    /// loader, the JDK's application loader is cortado's class path, and
    /// a loader of the program's own is one the VM has met (chapter 20).
    pub(crate) fn loader_of_object(&self, o: Ref) -> Option<Loader> {
        if o == 0 {
            Some(Loader::Boot)
        } else if o == self.app_loader_object() {
            Some(Loader::App)
        } else if o == self.loaders_static("PLATFORM_LOADER") {
            Some(Loader::Platform)
        } else {
            let all = self.program_loaders.lock().unwrap();
            let i = all.iter().position(|&l| l == o)?;
            Some(Loader::Program(i as u32))
        }
    }

    /// The loader that object `o` stands for, a new `Loader::Program`
    /// if the VM has not met it: what defineClass1 and defineClass2 do
    /// with a loader of the program's own (HotSpot makes its
    /// ClassLoaderData then, java_lang_ClassLoader::loader_data).
    pub(crate) fn loader_of_object_or_new(&mut self, o: Ref) -> Loader {
        if let Some(l) = self.loader_of_object(o) {
            return l;
        }
        let class = self.classes[self.class_id_of(o)].name.replace('/', ".");
        let hash = self.identity_hash(o);
        let mut all = self.program_loaders.lock().unwrap();
        let i = all.len() as u32;
        all.push(o);
        Loader::set_program_name(i, format!("'{class}' @{hash:x}"));
        Loader::Program(i)
    }

    /// The Module object of class `id`: its package's module in its
    /// loader's table, or the loader's unnamed module.
    pub(crate) fn module_object(&self, id: ClassId) -> Ref {
        let c = &self.classes[id];
        if let Some(a) = c.array {
            return match a.component {
                Some(e) => self.module_object(e),
                None => self.mods().java_base,
            };
        }
        let loader = self.loader_object(c.loader);
        let pkg = crate::class::package(&c.name).to_string();
        {
            let m = self.mods();
            if let Some(&i) = m.packages.get(&(loader, pkg)) {
                return m.entries[i].object;
            }
            if loader == 0 {
                return m.boot_unnamed;
            }
        }
        let at = self.off("java/lang/ClassLoader", "unnamedModule");
        self.heap.get::<u32>(loader, at)
    }

    /// A new mirror's module and class loader fields (HotSpot's
    /// java_lang_Class::create_mirror sets both).
    pub(crate) fn set_mirror_module(&mut self, mirror: Ref, id: ClassId) {
        let module = self.module_object(id);
        let loader = self.loader_object(self.classes[id].loader);
        self.heap.put_ref(mirror, self.off(CLASS, "module"), module);
        self.heap
            .put_ref(mirror, self.off(CLASS, "classLoader"), loader);
    }

    /// Module.defineModule0(Module, boolean isOpen, String version,
    /// String location, Object[] packages): HotSpot's
    /// Modules::define_module.
    pub(crate) fn define_module(
        &mut self,
        module: Ref,
        open: bool,
        location: Ref,
        pns: Ref,
    ) -> Result<(), Abort> {
        let name_ref = self.heap.get::<u32>(module, self.off(MODULE, "name"));
        if name_ref == 0 {
            let e = "java.lang.IllegalArgumentException";
            return Err(Abort::exception(e, "Module name cannot be null"));
        }
        let name: Arc<str> = self.string(name_ref).into();
        let loader = self.heap.get::<u32>(module, self.off(MODULE, "loader"));
        let mut packages = Vec::new();
        if pns != 0 {
            let n = self.heap.get::<i32>(pns, crate::object::LENGTH);
            let base = crate::object::array_base(crate::object::Kind::Ref);
            for i in 0..n as usize {
                let p = self.heap.get::<u32>(pns, base + 4 * i);
                packages.push(self.string(p).replace('.', "/"));
            }
        }
        let mut m = self.mods();
        let i = m.entries.len();
        for p in &packages {
            let key = (loader, p.clone());
            if let Some(&j) = m.packages.get(&key) {
                let other = m.entries[j].name.clone();
                let msg = format!(
                    "Package {} for module {name} is already in another \
                     module, {other}, defined to the class loader",
                    p.replace('/', ".")
                );
                let e = "java.lang.IllegalStateException";
                return Err(Abort::exception(e, msg));
            }
            m.packages.insert(key, i);
        }
        let exports = packages
            .iter()
            .map(|p| (p.clone(), Exports::default()))
            .collect();
        m.entries.push(ModuleEntry {
            object: module,
            name: name.clone(),
            open,
            reads: Vec::new(),
            reads_all_unnamed: false,
            exports,
        });
        m.by_object.insert(module, i);
        drop(m);
        if self.trace.module {
            let loc = if location == 0 {
                "NULL".to_string()
            } else {
                self.string(location)
            };
            eprintln!("[module,load] {name} location: {loc}");
        }
        if &*name == "java.base" {
            self.mods().java_base = module;
            self.patch_java_base(module);
        }
        Ok(())
    }

    /// Mirrors made before java.base was defined get it as their module
    /// now (ModuleEntryTable::patch_javabase_entries): every class
    /// loaded so far is java.base's, and so are the primitive types.
    fn patch_java_base(&mut self, module: Ref) {
        let at = self.off(CLASS, "module");
        let mirrors: Vec<Ref> = self
            .classes
            .iter()
            .map(|c| c.mirror.get())
            .chain(self.primitives.lock().unwrap().iter().map(|p| p.1))
            .filter(|&m| m != 0)
            .collect();
        for m in mirrors {
            self.heap.put_ref(m, at, module);
        }
    }

    /// Module.addReads0(from, to); a null `to` means every unnamed
    /// module.
    pub(crate) fn add_reads(&mut self, from: Ref, to: Ref) {
        let mut m = self.mods();
        let Some(&i) = m.by_object.get(&from) else {
            return; // an unnamed module reads everyone already
        };
        let e = &mut m.entries[i];
        if to == 0 {
            e.reads_all_unnamed = true;
        } else if !e.reads.contains(&to) {
            e.reads.push(to);
        }
    }

    /// addExports0 (to one module), addExportsToAll0 (`to` = None,
    /// `unnamed` false) and addExportsToAllUnnamed0.
    pub(crate) fn add_exports(
        &mut self,
        from: Ref,
        pn: Ref,
        to: Option<Ref>,
        unnamed: bool,
    ) {
        let pkg = self.string(pn).replace('.', "/");
        let mut m = self.mods();
        let Some(&i) = m.by_object.get(&from) else {
            return; // an unnamed module exports everything
        };
        let Some(x) = m.entries[i].exports.get_mut(&pkg) else {
            return;
        };
        match to {
            _ if unnamed => x.all_unnamed = true,
            None => x.all = true,
            Some(m) if !x.to.contains(&m) => x.to.push(m),
            Some(_) => {}
        }
    }

    /// The named module entry of class `c`, if its module is named.
    fn entry_of(&self, c: &Class) -> Option<ModuleEntry> {
        let loader = self.loader_object(c.loader);
        let pkg = crate::class::package(&c.name).to_string();
        let m = self.mods();
        let &i = m.packages.get(&(loader, pkg))?;
        Some(m.entries[i].clone())
    }

    /// The module graph, locked (chapter 15).
    pub(crate) fn mods(
        &self,
    ) -> std::sync::MutexGuard<'_, crate::module::Modules> {
        self.modules.lock().expect("the module graph")
    }

    /// JVMS 5.4.4's module half of class access, for a public class `to`
    /// used from `from` (HotSpot's Reflection::verify_class_access): the
    /// accessor's module must read the class's, and the class's module
    /// must export its package to the accessor's. None if allowed, else
    /// HotSpot's message.
    pub(crate) fn module_access(
        &mut self,
        from: &Class,
        to: &Class,
    ) -> Option<String> {
        let (mf, mt) = (self.entry_of(from), self.entry_of(to));
        let Some(mt) = mt else {
            return None; // an unnamed module exports all its packages
        };
        let mf = mf.as_ref();
        if mf.is_some_and(|m| m.object == mt.object) {
            return None;
        }
        let java_base = self.mods().java_base;
        let reads = match mf {
            None => true,
            Some(m) => {
                m.object == mt.object
                    || mt.object == java_base
                    || m.reads.contains(&mt.object)
            }
        };
        let (from_name, to_name) = (dotted(&from.name), dotted(&to.name));
        let mt_name = mt.name.clone();
        if !reads {
            let m = mf.map_or("".into(), |m| m.name.clone());
            return Some(format!(
                "class {from_name} (in module {m}) cannot access class \
                 {to_name} (in module {mt_name}) because module {m} does \
                 not read module {mt_name}"
            ));
        }
        if mt.open {
            return None;
        }
        let pkg = crate::class::package(&to.name);
        let x = mt.exports.get(pkg)?;
        let ok = x.all
            || match mf {
                None => x.all_unnamed,
                Some(m) => x.to.contains(&m.object),
            };
        if ok {
            return None;
        }
        let pkg = pkg.replace('/', ".");
        Some(match mf {
            Some(m) => format!(
                "class {from_name} (in module {0}) cannot access class \
                 {to_name} (in module {mt_name}) because module {mt_name} \
                 does not export {pkg} to module {0}",
                m.name
            ),
            None => {
                let unnamed = self.module_object(from.id);
                let h = self.identity_hash(unnamed);
                format!(
                    "class {from_name} (in unnamed module @0x{h:x}) cannot \
                     access class {to_name} (in module {mt_name}) because \
                     module {mt_name} does not export {pkg} to unnamed \
                     module @0x{h:x}"
                )
            }
        })
    }
}

const LOADERS: &str = "jdk/internal/loader/ClassLoaders";

fn dotted(n: &str) -> String {
    n.replace('/', ".")
}

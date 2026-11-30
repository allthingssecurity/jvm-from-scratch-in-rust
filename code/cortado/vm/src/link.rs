//! Linking calls: method resolution (JVMS 5.4.3.3, 5.4.3.4), access
//! control and nestmates (5.4.4), overriding (5.4.5) and selection
//! (5.4.6). Selection is done once per class, when it is loaded, into a
//! vtable and an itable; invokevirtual and invokeinterface then only
//! index them. The subtype test of checkcast, instanceof and aastore
//! lives here too.
use crate::abort::Abort;
use crate::class::{Class, ClassId, Entry, Itable, Method, java_signature};
use crate::object::Kind;
use crate::op;
use crate::runtime::Vm;
use classfile::access;
use classfile::descriptor;
use std::rc::Rc;

/// java.lang.Object's instance methods. Every class inherits them, but
/// cortado cannot load Object before chapter 10.
const OBJECT_METHODS: [(&str, &str); 11] = [
    ("hashCode", "()I"),
    ("equals", "(Ljava/lang/Object;)Z"),
    ("toString", "()Ljava/lang/String;"),
    ("getClass", "()Ljava/lang/Class;"),
    ("notify", "()V"),
    ("notifyAll", "()V"),
    ("wait", "()V"),
    ("wait", "(J)V"),
    ("wait", "(JI)V"),
    ("clone", "()Ljava/lang/Object;"),
    ("finalize", "()V"),
];

fn object_method(name: &str, desc: &str) -> Option<Abort> {
    let found = name == "<init>" || OBJECT_METHODS.contains(&(name, desc));
    found
        .then(|| Abort::unsupported("calling a method of java.lang.Object", 10))
}

fn icce(msg: String) -> Abort {
    Abort::exception("java.lang.IncompatibleClassChangeError", msg)
}

fn same_sig(a: &Method, b: &Method) -> bool {
    a.name == b.name && a.descriptor == b.descriptor
}

fn dotted(name: &str) -> String {
    name.replace('/', ".")
}

impl Vm {
    /// Fills in what loading computes for calls: every superinterface,
    /// the vtable and the itable. JVMS 5.4.2 already selects methods
    /// (5.4.6) during preparation, to impose loading constraints; cortado
    /// keeps the answers. `c` is not in the class table yet; its
    /// superclass and superinterfaces are.
    pub(crate) fn link_methods(&self, c: &mut Class) {
        let mut all = match c.super_class {
            Some(s) => self.classes[s].all_interfaces.clone(),
            None => Vec::new(),
        };
        for &i in &c.interfaces {
            let supers = &self.classes[i].all_interfaces;
            for &j in supers.iter().chain([i].iter()) {
                if !all.contains(&j) {
                    all.push(j);
                }
            }
        }
        c.all_interfaces = all;
        if c.is_interface() {
            return;
        }
        c.vtable = self.vtable(c);
        c.itable = c
            .all_interfaces
            .iter()
            .map(|&i| Itable {
                interface: i,
                methods: self.classes[i]
                    .itable_methods()
                    .map(|im| self.select(c, &c.vtable, im))
                    .collect(),
            })
            .collect();
    }

    /// The superclass's vtable, each entry replaced by a method of `c`
    /// that overrides it (JVMS 5.4.5), the methods that override nothing
    /// appended; then an entry for each interface method no class in the
    /// chain declares, holding what JVMS 5.4.6 step 3 selects.
    fn vtable(&self, c: &Class) -> Vec<Rc<Method>> {
        let mut vt = match c.super_class {
            Some(s) => self.classes[s].vtable.clone(),
            None => Vec::new(),
        };
        for m in c.methods.iter().filter(|m| m.is_virtual()) {
            let mut placed = false;
            for (i, e) in vt.iter_mut().enumerate() {
                if self.overrides(m, c, i, e) {
                    *e = m.clone();
                    placed = true;
                }
            }
            if !placed {
                vt.push(m.clone());
            }
        }
        // `c` is not in the class table yet, and is not an interface.
        let from_interface = |m: &Method| {
            m.conflict.is_some()
                || (m.class != c.id && self.classes[m.class].is_interface())
        };
        for &i in &c.all_interfaces {
            for im in self.classes[i].itable_methods() {
                let at = vt.iter().position(|e| same_sig(e, im));
                if at.is_some_and(|k| !from_interface(&vt[k])) {
                    continue; // a class declares it: step 2 wins
                }
                let m = self.interface_choice(c, &im.name, &im.descriptor);
                match at {
                    Some(k) => vt[k] = m,
                    None => vt.push(m),
                }
            }
        }
        vt
    }

    /// JVMS 5.4.5: can `mc`, declared in `c`, override `ma`, the entry at
    /// vtable index `i`? A method with package access can be overridden
    /// only from its own package, or through a method in between that
    /// overrides it (part b): one that held index `i` in a superclass.
    fn overrides(&self, mc: &Method, c: &Class, i: usize, ma: &Method) -> bool {
        let direct = |ma: &Method| {
            same_sig(mc, ma)
                && (ma.access & (access::PUBLIC | access::PROTECTED) != 0
                    || ma.package() == mc.package())
        };
        if !same_sig(mc, ma) || mc.is_private() {
            return false;
        }
        let mut s = c.super_class;
        let mut seen = direct(ma);
        while let Some(k) = s {
            if seen {
                break;
            }
            let k = &self.classes[k];
            seen = k.vtable.get(i).is_some_and(|m| direct(m));
            s = k.super_class;
        }
        seen
    }

    /// JVMS 5.4.6: the method selected for `mr` in class `c`: the nearest
    /// class in the chain that declares an instance method overriding
    /// it, else the vtable entry the interfaces gave it.
    fn select(&self, c: &Class, vt: &[Rc<Method>], mr: &Method) -> Rc<Method> {
        let mut k = Some(c);
        while let Some(class) = k {
            let found = class
                .methods
                .iter()
                .find(|m| same_sig(m, mr) && !m.is_static() && !m.is_private());
            if let Some(m) = found {
                return m.clone();
            }
            k = class.super_class.map(|s| &*self.classes[s]);
        }
        let entry = vt.iter().rev().find(|e| same_sig(e, mr));
        entry
            .expect("a vtable entry for every interface method")
            .clone()
    }

    /// JVMS 5.4.3.3: the maximally-specific superinterface methods of `c`
    /// with this name and descriptor: declared in a superinterface, not
    /// private or static, and not in a superinterface of the interface
    /// of another one.
    fn maximally_specific(
        &self,
        c: &Class,
        name: &str,
        desc: &str,
    ) -> Vec<Rc<Method>> {
        let found: Vec<&Rc<Method>> = c
            .all_interfaces
            .iter()
            .filter_map(|&i| self.classes[i].method(name, desc))
            .filter(|m| !m.is_private() && !m.is_static())
            .collect();
        let below = |a: &Method, b: &Method| {
            a.class != b.class
                && self.classes[b.class].all_interfaces.contains(&a.class)
        };
        found
            .iter()
            .filter(|m| !found.iter().any(|n| below(m, n)))
            .map(|m| (*m).clone())
            .collect()
    }

    /// JVMS 5.4.6 step 3: the one non-abstract maximally-specific method.
    /// If there is none, an abstract one stands in, and a call throws
    /// AbstractMethodError; if there are several, a method made here
    /// throws IncompatibleClassChangeError when called.
    fn interface_choice(
        &self,
        c: &Class,
        name: &str,
        desc: &str,
    ) -> Rc<Method> {
        let ms = self.maximally_specific(c, name, desc);
        let concrete: Vec<&Rc<Method>> =
            ms.iter().filter(|m| !m.is_abstract()).collect();
        match concrete.len() {
            0 => ms[0].clone(),
            1 => concrete[0].clone(),
            _ => {
                let names: Vec<String> = ms
                    .iter()
                    .map(|m| format!(" {}.{}", m.class_name, m.name))
                    .collect();
                let msg =
                    format!("Conflicting default methods:{}", names.concat());
                Rc::new(Method::conflict(c, name, desc, msg))
            }
        }
    }

    /// Resolves the Methodref or InterfaceMethodref at `index` for the
    /// invoke instruction `opcode`: JVMS 5.4.3.3 for a class, 5.4.3.4 for
    /// an interface, then access control (5.4.4). The messages are
    /// HotSpot's (linkResolver.cpp).
    pub(crate) fn resolve_method(
        &mut self,
        from: &Class,
        index: u16,
        opcode: u8,
    ) -> Result<(Rc<Method>, ClassId), Abort> {
        let Some((class, name, desc)) = from.member_ref(index) else {
            let e = format!("constant pool index {index} is not a Methodref");
            return Err(Abort::exception("java.lang.VerifyError", e));
        };
        let sig = || java_signature(class, name, desc);
        if class == "java/lang/Object" {
            return Err(object_method(name, desc).unwrap_or_else(|| {
                let msg = format!("'{}'", sig());
                Abort::exception("java.lang.NoSuchMethodError", msg)
            }));
        }
        let id = self.load(class)?;
        self.check_class_access(from, id)?;
        let c = self.classes[id].clone();
        let tag_is_interface = from.is_interface_ref(index);
        let found = if c.is_interface() {
            if opcode == op::INVOKEVIRTUAL {
                let n = dotted(class);
                return Err(icce(format!(
                    "Found interface {n}, but class was expected"
                )));
            }
            if !tag_is_interface {
                let s = sig();
                let m =
                    format!("Method '{s}' must be InterfaceMethodref constant");
                return Err(icce(m));
            }
            // JVMS 5.4.3.4: C itself, then Object's public methods, then
            // the superinterfaces.
            if let Some(m) = c.method(name, desc) {
                Some(m.clone())
            } else if let Some(e) = object_method(name, desc) {
                return Err(e);
            } else {
                self.in_superinterfaces(&c, name, desc)
            }
        } else {
            if opcode == op::INVOKEINTERFACE {
                let n = dotted(class);
                return Err(icce(format!(
                    "Found class {n}, but interface was expected"
                )));
            }
            if tag_is_interface {
                let s = sig();
                return Err(icce(format!(
                    "Method '{s}' must be Methodref constant"
                )));
            }
            // JVMS 5.4.3.3: C and its superclasses, then (Object being
            // the last superclass) Object, then the superinterfaces.
            match self.find_method(id, name, desc) {
                Some(m) => Some(m),
                None => match object_method(name, desc) {
                    Some(e) => return Err(e),
                    None => self.in_superinterfaces(&c, name, desc),
                },
            }
        };
        let m = found.ok_or_else(|| {
            Abort::exception(
                "java.lang.NoSuchMethodError",
                format!("'{}'", sig()),
            )
        })?;
        self.check_access(from, &m)?;
        Ok((m, id))
    }

    /// The end of method lookup in JVMS 5.4.3.3 and 5.4.3.4: the one
    /// non-abstract maximally-specific method, else any superinterface
    /// method that is neither private nor static.
    fn in_superinterfaces(
        &self,
        c: &Class,
        name: &str,
        desc: &str,
    ) -> Option<Rc<Method>> {
        let ms = self.maximally_specific(c, name, desc);
        let mut concrete = ms.iter().filter(|m| !m.is_abstract());
        if let (Some(m), None) = (concrete.next(), concrete.next()) {
            return Some(m.clone());
        }
        c.all_interfaces
            .iter()
            .filter_map(|&i| self.classes[i].method(name, desc))
            .find(|m| !m.is_private() && !m.is_static())
            .cloned()
    }

    /// The cache entry invokevirtual and invokeinterface keep: a private
    /// method is selected as it is (JVMS 5.4.6); any other is a vtable
    /// index, or an interface and an index into its part of an itable.
    pub(crate) fn resolve_virtual(
        &mut self,
        from: &Class,
        index: u16,
        opcode: u8,
    ) -> Result<Entry, Abort> {
        let (m, id) = self.resolve_method(from, index, opcode)?;
        if m.is_static() {
            let s =
                java_signature(&self.classes[id].name, &m.name, &m.descriptor);
            let msg = if opcode == op::INVOKEINTERFACE {
                format!("Expected instance not static method '{s}'")
            } else {
                format!("Expecting non-static method '{s}'")
            };
            return Err(icce(msg));
        }
        let entry = if opcode == op::INVOKEINTERFACE {
            let i = &self.classes[m.class];
            let at = i.itable_methods().position(|x| Rc::ptr_eq(x, &m));
            Entry::Interface(m, id, at)
        } else if m.is_private() {
            Entry::Method(m)
        } else {
            // A method declared in a class sits at the same index in the
            // vtables of all its subclasses. One the class only inherits
            // from an interface sits where the named class put it.
            let at = if self.classes[m.class].is_interface() {
                let named = &self.classes[id].vtable;
                named.iter().position(|x| same_sig(x, &m))
            } else {
                let own = &self.classes[m.class].vtable;
                own.iter().position(|x| Rc::ptr_eq(x, &m))
            };
            Entry::Virtual(m, at.expect("a vtable entry for every method"))
        };
        let _ = from.cache[usize::from(index)].set(entry.clone());
        Ok(entry)
    }

    /// invokespecial (JVMS 6.5): constructors, private methods,
    /// `super.m()` and `I.super.m()`. Its lookup starts in the direct
    /// superclass of the current class when the named class is a
    /// superclass (JVMS 4.1: since Java 8 every class counts as
    /// ACC_SUPER), and otherwise in the named class or interface.
    pub(crate) fn resolve_special(
        &mut self,
        from: &Class,
        index: u16,
    ) -> Result<Entry, Abort> {
        if let Some(("java/lang/Object", "<init>", "()V")) =
            from.member_ref(index)
        {
            let _ = from.cache[usize::from(index)].set(Entry::ObjectInit);
            return Ok(Entry::ObjectInit);
        }
        let (m, id) = self.resolve_method(from, index, op::INVOKESPECIAL)?;
        let named = self.classes[id].clone();
        let sig = || java_signature(&named.name, &m.name, &m.descriptor);
        if m.name == "<init>" {
            if m.class != id {
                let e = "java.lang.NoSuchMethodError";
                return Err(Abort::exception(e, format!("'{}'", sig())));
            }
        } else if m.is_static() {
            return Err(icce(format!(
                "Expecting non-static method '{}'",
                sig()
            )));
        }
        if named.is_interface()
            && !from.interfaces.contains(&id)
            && from.id != id
        {
            let msg = format!(
                "Interface method reference: '{}', is in an indirect \
                 superinterface of {}",
                sig(),
                dotted(&from.name)
            );
            return Err(icce(msg));
        }
        let selected = if m.name == "<init>" || m.is_private() {
            m
        } else {
            let start = match from.super_class {
                Some(s)
                    if !named.is_interface()
                        && self.is_subclass(from.id, id) =>
                {
                    s
                }
                _ => id,
            };
            let c = self.classes[start].clone();
            match self.find_method(start, &m.name, &m.descriptor) {
                Some(x) if !x.is_static() => x,
                _ => self.interface_choice(&c, &m.name, &m.descriptor),
            }
        };
        let entry = Entry::Method(selected);
        let _ = from.cache[usize::from(index)].set(entry.clone());
        Ok(entry)
    }

    /// Whether `sub` is a proper subclass of `sup`.
    fn is_subclass(&self, sub: ClassId, sup: ClassId) -> bool {
        let mut c = self.classes[sub].super_class;
        while let Some(k) = c {
            if k == sup {
                return true;
            }
            c = self.classes[k].super_class;
        }
        false
    }

    /// What a selected method does instead of running: a conflict throws
    /// IncompatibleClassChangeError, an abstract method
    /// AbstractMethodError, with HotSpot's message naming the receiver's
    /// class and the resolved method.
    pub(crate) fn not_callable(
        &self,
        m: &Method,
        resolved: &Method,
        receiver: ClassId,
    ) -> Option<Abort> {
        if let Some(msg) = &m.conflict {
            return Some(icce(msg.clone()));
        }
        if !m.is_abstract() {
            return None;
        }
        let r = &self.classes[resolved.class];
        let d = descriptor::method(&resolved.descriptor);
        let ret = d.as_ref().and_then(|d| d.ret.as_ref());
        let ret = ret.map_or("void".to_string(), |t| t.to_string());
        let params: Vec<String> = d
            .map(|d| d.params.iter().map(|t| t.to_string()).collect())
            .unwrap_or_default();
        let abs = if resolved.is_abstract() {
            "abstract "
        } else {
            ""
        };
        let msg = format!(
            "Receiver class {} does not define or inherit an implementation \
             of the resolved method '{abs}{ret} {}({})' of {} {}.",
            dotted(&self.classes[receiver].name),
            resolved.name,
            params.join(", "),
            r.kind(),
            dotted(&r.name),
        );
        Some(Abort::exception("java.lang.AbstractMethodError", msg))
    }

    /// JVMS 5.4.4 for classes: a class that is not public is accessible
    /// only from its own package.
    pub(crate) fn check_class_access(
        &self,
        from: &Class,
        id: ClassId,
    ) -> Result<(), Abort> {
        let c = &self.classes[id];
        // An array class is as accessible as its element class, which
        // loading it resolved; this chapter does not check that again.
        if c.array.is_some()
            || c.access() & access::PUBLIC != 0
            || c.package() == from.package()
        {
            return Ok(());
        }
        let msg = format!(
            "failed to access class {} from class {}",
            dotted(&c.name),
            dotted(&from.name)
        );
        Err(Abort::exception("java.lang.IllegalAccessError", msg))
    }

    /// JVMS 5.4.4 for methods: public; protected, from a subclass or the
    /// same package; package access, from the same package; private,
    /// from the same nest.
    fn check_access(&mut self, from: &Class, m: &Method) -> Result<(), Abort> {
        let same_package = m.package() == from.package();
        let ok = if m.access & access::PUBLIC != 0 {
            true
        } else if m.is_private() {
            m.class == from.id || self.nestmates(from.id, m.class)
        } else if m.access & access::PROTECTED != 0 {
            same_package || self.is_subclass(from.id, m.class)
        } else {
            same_package
        };
        if ok {
            return Ok(());
        }
        let kind = if m.is_private() {
            "private "
        } else if m.access & access::PROTECTED != 0 {
            "protected "
        } else {
            ""
        };
        let abs = if m.is_abstract() { "abstract " } else { "" };
        let mut msg = format!(
            "class {} tried to access {abs}{kind}method '{}'",
            dotted(&from.name),
            m.java_name()
        );
        // HotSpot adds why a nest host was not accepted.
        let why: Vec<String> = [from.id, m.class]
            .iter()
            .filter_map(|&k| self.classes[k].nest_host.get()?.1.clone())
            .collect();
        if !why.is_empty() {
            msg += &format!(", ({})", why.join(", "));
        }
        Err(Abort::exception("java.lang.IllegalAccessError", msg))
    }

    /// The nestmate test of JVMS 5.4.4.
    fn nestmates(&mut self, a: ClassId, b: ClassId) -> bool {
        a == b || self.nest_host(a) == self.nest_host(b)
    }

    /// JVMS 5.4.4: a class's nest host is the class its NestHost
    /// attribute names, if that class is in the same package and lists it
    /// in NestMembers; otherwise it is its own host. Determined once, the
    /// first time access control asks.
    fn nest_host(&mut self, id: ClassId) -> ClassId {
        if let Some((h, _)) = self.classes[id].nest_host.get() {
            return *h;
        }
        let c = self.classes[id].clone();
        let me = dotted(&c.name);
        let (host, why) = match c.nest_host_name().map(str::to_string) {
            None => {
                self.trace_nest(format!(
                    "Type {me} is not part of a nest: setting nest-host to self"
                ));
                (id, None)
            }
            Some(h) => match self.load(&h) {
                Err(e) => {
                    let why = format!(
                        "Nest host resolution of {me} with host {} failed: {e}",
                        dotted(&h)
                    );
                    (id, Some(why))
                }
                Ok(hid) => {
                    let host = &self.classes[hid];
                    let error = if host.package() != c.package() {
                        Some("types are in different packages")
                    } else if !host.lists_nest_member(&c.name) {
                        Some("current type is not listed as a nest member")
                    } else {
                        None
                    };
                    match error {
                        None => {
                            self.trace_nest(format!(
                                "Resolved nest-host of {me} to {}",
                                dotted(&h)
                            ));
                            (hid, None)
                        }
                        Some(e) => {
                            let why = format!(
                                "Type {me} is not a nest member of type {}: \
                                 {e}",
                                dotted(&h)
                            );
                            (id, Some(why))
                        }
                    }
                }
            },
        };
        if let Some(w) = &why {
            self.trace_nest(w.clone());
        }
        let _ = self.classes[id].nest_host.set((host, why));
        host
    }

    fn trace_nest(&self, line: String) {
        if self.trace.nest {
            eprintln!("[class,nestmates] {line}");
        }
    }

    /// The subtype test of checkcast, instanceof and aastore (JVMS 6.5
    /// checkcast): may a value of class `s` be used as a `t`? `t` None is
    /// java.lang.Object, which every class and array is.
    pub(crate) fn is_subtype(&self, s: ClassId, t: Option<ClassId>) -> bool {
        let Some(t) = t else { return true };
        if s == t {
            return true;
        }
        let (sc, tc) = (&self.classes[s], &self.classes[t]);
        match (sc.array, tc.array) {
            (None, None) if tc.is_interface() => sc.all_interfaces.contains(&t),
            (None, None) => self.is_subclass(s, t),
            // An array is an Object (above), a Cloneable and a
            // Serializable (JLS 4.10.3); chapter 10 loads those two.
            (Some(_), None) => {
                tc.is_interface()
                    && matches!(
                        tc.name.as_str(),
                        "java/lang/Cloneable" | "java/io/Serializable"
                    )
            }
            // SC[] is a TC[] if SC is a TC; primitive arrays only match
            // themselves, which s == t caught.
            (Some(a), Some(b)) => {
                a.elem == Kind::Ref
                    && b.elem == Kind::Ref
                    && match (a.component, b.component) {
                        (_, None) => true,
                        (None, Some(_)) => false,
                        (Some(x), y) => self.is_subtype(x, y),
                    }
            }
            (None, Some(_)) => false,
        }
    }

    /// `-Xtrace:vtable`: a class's vtable and itable, as loading built
    /// them.
    pub(crate) fn print_tables(&self, id: ClassId) {
        let c = &self.classes[id];
        if c.is_interface() || c.array.is_some() {
            return;
        }
        let who = |m: &Method| {
            if m.conflict.is_some() {
                "(conflict)".to_string()
            } else if m.is_abstract() {
                format!("{}.{} (abstract)", m.class_name, m.name)
            } else {
                format!("{}.{}", m.class_name, m.name)
            }
        };
        eprintln!("[vtable] {}: {} entries", c.name, c.vtable.len());
        for (i, m) in c.vtable.iter().enumerate() {
            eprintln!(
                "[vtable]  {i:3} {}{} -> {}",
                m.name,
                m.descriptor,
                who(m)
            );
        }
        for t in &c.itable {
            let iface = &self.classes[t.interface];
            eprintln!("[itable] {}: interface {}", c.name, iface.name);
            for (i, (m, im)) in
                t.methods.iter().zip(iface.itable_methods()).enumerate()
            {
                eprintln!(
                    "[itable]  {i:3} {}{} -> {}",
                    im.name,
                    im.descriptor,
                    who(m)
                );
            }
        }
    }
}

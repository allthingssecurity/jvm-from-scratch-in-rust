//! java.lang.invoke's side of the VM: method handles, invokedynamic and
//! dynamically-computed constants (JVMS 5.4.3.5, 5.4.3.6).
//!
//! The JDK does most of this in Java. The VM resolves symbolic
//! references for it (`MemberName`, through MethodHandleNatives.resolve),
//! calls its bootstrap code when a call site or constant needs linking
//! (linkCallSite, linkMethod, linkDynamicConstant), and runs the five
//! intrinsics a method handle finally calls: invokeBasic, which jumps to
//! the code of a handle's LambdaForm, and linkToStatic, linkToSpecial,
//! linkToVirtual and linkToInterface, which jump to a method named by a
//! trailing MemberName. HotSpot's are in methodHandles.cpp and in the
//! assembly of methodHandles_x86.cpp.
use crate::abort::Abort;
use crate::class::{
    ClassId, ClassRef, Entry, Intrinsic, Loader, Method, MethodRef, same_method,
};
use crate::heap::Ref;
use crate::interp::Thread;
use crate::mirror::CLASS;
use crate::object::{self, Kind};
use crate::runtime::Vm;
use classfile::descriptor::{self, FieldType};
use classfile::{Attribute, Constant, access};
use std::sync::atomic::Ordering;

pub(crate) const MH: &str = "java/lang/invoke/MethodHandle";
pub(crate) const VH: &str = "java/lang/invoke/VarHandle";
const MN: &str = "java/lang/invoke/MemberName";
const RMN: &str = "java/lang/invoke/ResolvedMethodName";
const MHN: &str = "java/lang/invoke/MethodHandleNatives";
const MT: &str = "java/lang/invoke/MethodType";
const LF: &str = "java/lang/invoke/LambdaForm";

// MemberName's flags (MethodHandleNatives.Constants).
const IS_METHOD: i32 = 0x0001_0000;
const IS_CONSTRUCTOR: i32 = 0x0002_0000;
const IS_FIELD: i32 = 0x0004_0000;
const ALL_KINDS: i32 = 0x000f_0000;
const CALLER_SENSITIVE: i32 = 0x0010_0000;
const TRUSTED_FINAL: i32 = 0x0020_0000;
const REF_SHIFT: i32 = 24;

// Reference kinds (JVMS 5.4.3.5, Table 5.4.3.5-A).
const REF_GET_FIELD: i32 = 1;
const REF_GET_STATIC: i32 = 2;
const REF_PUT_FIELD: i32 = 3;
const REF_PUT_STATIC: i32 = 4;
const REF_INVOKE_VIRTUAL: i32 = 5;
const REF_INVOKE_STATIC: i32 = 6;
const REF_INVOKE_SPECIAL: i32 = 7;
const REF_INVOKE_INTERFACE: i32 = 9;

/// HotSpot's Method::nonvirtual_vtable_index: a call bound directly.
const NONVIRTUAL: i64 = -2;

/// The access flags HotSpot keeps in a MemberName
/// (JVM_RECOGNIZED_METHOD_MODIFIERS, JVM_RECOGNIZED_FIELD_MODIFIERS).
const METHOD_MODIFIERS: u16 = 0x1dff;
const FIELD_MODIFIERS: u16 = 0x50df;

/// What `vmtarget` holds for an intrinsic: these high bits and its
/// index in the VM's table of them.
const INTRINSIC_TAG: i64 = 0xffff_ffff << 32;

/// A failed link, as HotSpot records it: the error's class and message,
/// and its cause's.
#[derive(Clone)]
pub(crate) struct LinkError {
    class: String,
    message: String,
    cause: Option<(String, String)>,
}

/// How a call site, linked, is called: the method the JDK chose and the
/// extra argument it wants appended (JVMS 6.5 invokedynamic).
#[derive(Clone)]
pub(crate) struct Linked {
    pub invoker: MethodRef,
    /// A Cell, because a moving collector rewrites it (chapter 14).
    pub appendix: crate::sync::Cell<Ref>,
}

impl Vm {
    /// `-Xtrace:indy`'s last line: how often each intrinsic ran.
    pub fn intrinsic_report(&self) -> String {
        let names = [
            "invokeBasic",
            "linkToVirtual",
            "linkToStatic",
            "linkToSpecial",
            "linkToInterface",
            "linkToNative",
        ];
        let parts: Vec<String> = names
            .iter()
            .zip(&self.intrinsic_calls)
            .map(|(n, c)| format!("{n} {}", c.load(Ordering::Relaxed)))
            .collect();
        format!("[indy] intrinsic calls: {}", parts.join(", "))
    }

    /// What to remember of exception `ex` if it is a LinkageError, the
    /// errors that resolution keeps (JVMS 5.4.3).
    pub(crate) fn linkage_error(&mut self, ex: Ref) -> Option<LinkError> {
        let le = self
            .load_with(Loader::Boot, "java/lang/LinkageError")
            .ok()?;
        if !self.is_subtype(self.class_id_of(ex), le) {
            return None;
        }
        let describe = |vm: &Vm, x: Ref| {
            let class = vm.classes[vm.class_id_of(x)].name.replace('/', ".");
            let m = vm
                .heap
                .get::<u32>(x, vm.off("java/lang/Throwable", "detailMessage"));
            (class, if m == 0 { String::new() } else { vm.string(m) })
        };
        let (class, message) = describe(self, ex);
        let c = self
            .heap
            .get::<u32>(ex, self.off("java/lang/Throwable", "cause"));
        let cause = (c != 0 && c != ex).then(|| describe(self, c));
        Some(LinkError {
            class,
            message,
            cause,
        })
    }

    /// A new exception for a link that failed before (throw_resolution_error).
    pub(crate) fn resolution_error(
        &mut self,
        t: &mut Thread,
        e: &LinkError,
    ) -> Abort {
        let cause = match &e.cause {
            Some((c, m)) => match self.new_throwable(t, c, m) {
                Ok(r) => r,
                Err(x) => return x,
            },
            None => 0,
        };
        match self.new_throwable(t, &e.class, &e.message) {
            Ok(r) => {
                if cause != 0 {
                    self.set_cause(r, cause);
                }
                Abort::thrown(r)
            }
            Err(x) => x,
        }
    }

    /// The intrinsic `kind` for a call with descriptor `desc`, made once
    /// per descriptor (SystemDictionary::find_method_handle_intrinsic).
    pub(crate) fn intrinsic_method(
        &mut self,
        kind: Intrinsic,
        name: &str,
        desc: &str,
    ) -> MethodRef {
        let key = (kind, desc.to_string());
        let mh = self.classes[self.known(MH)];
        let mut t = self.intrinsics.lock().expect("intrinsics");
        if let Some(&i) = t.index.get(&key) {
            return t.methods[i];
        }
        let m: MethodRef =
            Box::leak(Box::new(Method::intrinsic(mh, kind, name, desc)));
        let i = t.methods.len();
        t.index.insert(key, i);
        t.methods.push(m);
        m
    }

    /// JVMS 2.9.3: whether `name` in class `id` is signature polymorphic:
    /// declared in MethodHandle or VarHandle, native, varargs, with one
    /// Object[] parameter.
    pub(crate) fn is_signature_polymorphic(
        &self,
        id: ClassId,
        name: &str,
    ) -> bool {
        let c = &self.classes[id];
        if c.name != MH && c.name != VH {
            return false;
        }
        c.methods.iter().any(|m| {
            m.name == name
                && m.is_native()
                && m.access & 0x80 != 0
                && m.descriptor.starts_with("([Ljava/lang/Object;)")
        })
    }

    /// The method a call of signature polymorphic `name` resolves to, if
    /// it is one of the intrinsics (JVMS 5.4.3.3 step 2: any descriptor
    /// matches): invokeBasic for invokevirtual, the linkTo* for
    /// invokestatic.
    pub(crate) fn polymorphic_intrinsic(
        &mut self,
        id: ClassId,
        name: &str,
        desc: &str,
    ) -> Option<MethodRef> {
        if !self.is_signature_polymorphic(id, name) {
            return None;
        }
        let kind = Intrinsic::of(name)?;
        Some(self.intrinsic_method(kind, name, desc))
    }

    /// `vmtarget`, ResolvedMethodName's injected field: which method,
    /// as the class's index (plus one) and the method's position in it.
    fn vmtarget_of(&self, m: &MethodRef) -> Option<i64> {
        if m.intrinsic.is_some() {
            let t = self.intrinsics.lock().expect("intrinsics");
            let i = t.methods.iter().position(|x| same_method(x, m))?;
            return Some(INTRINSIC_TAG | i as i64);
        }
        let all = &self.classes[m.class].methods;
        let i = all.iter().position(|x| same_method(x, m))?;
        Some(((m.class as i64 + 1) << 32) | i as i64)
    }

    fn method_at(&self, v: i64) -> Option<MethodRef> {
        let (hi, lo) = ((v >> 32) as u32, (v & 0xffff_ffff) as usize);
        if v & INTRINSIC_TAG == INTRINSIC_TAG {
            let t = self.intrinsics.lock().expect("intrinsics");
            return t.methods.get(lo).cloned();
        }
        let c = self.classes.get((hi as usize).checked_sub(1)?)?;
        c.methods.get(lo).cloned()
    }

    /// The ResolvedMethodName for `m`, one per method, as HotSpot keeps
    /// them in its ResolvedMethodTable.
    fn resolved_method_name(&mut self, m: &MethodRef) -> Result<Ref, Abort> {
        let Some(v) = self.vmtarget_of(m) else {
            let e = format!("no MemberName for {}", m.full_name());
            return Err(Abort::exception("java.lang.InternalError", e));
        };
        if let Some(&r) = self.resolved_names.lock().unwrap().get(&v) {
            return Ok(r);
        }
        let id = self.load_with(Loader::Boot, RMN)?;
        self.link(id)?;
        let r = self.new_object(id)?;
        self.heap.put::<i64>(r, self.off(RMN, "vmtarget"), v);
        let holder = self.mirror(m.class)?;
        self.heap.put_ref(r, self.off(RMN, "vmholder"), holder);
        // Another thread may have made one meanwhile: the first counts.
        let mut names = self.resolved_names.lock().expect("names");
        Ok(*names.entry(v).or_insert(r))
    }

    /// The method a MemberName names, through its ResolvedMethodName.
    pub(crate) fn member_method(&self, mn: Ref) -> Option<MethodRef> {
        if mn == 0 {
            return None;
        }
        let rmn = self.heap.get::<u32>(mn, self.off(MN, "method"));
        if rmn == 0 {
            return None;
        }
        self.method_at(self.heap.get::<i64>(rmn, self.off(RMN, "vmtarget")))
    }

    /// The method an intrinsic call jumps to, for the arguments on the
    /// stack (`this` first), and whether the last of them, a MemberName,
    /// is dropped first (methodHandles_x86.cpp,
    /// generate_method_handle_dispatch).
    pub(crate) fn select_intrinsic(
        &mut self,
        kind: Intrinsic,
        args: &[u64],
    ) -> Result<(MethodRef, bool), Abort> {
        self.intrinsic_calls[kind as usize].fetch_add(1, Ordering::Relaxed);
        let npe = || Abort::exception("java.lang.NullPointerException", "");
        let broken = |what: &str| {
            let e = format!("{what} has no method to call");
            Abort::exception("java.lang.InternalError", e)
        };
        if kind == Intrinsic::InvokeBasic {
            // mh.form.vmentry: the MemberName of the LambdaForm's code.
            let mh = args[0] as Ref;
            if mh == 0 {
                return Err(npe());
            }
            let form = self.heap.get::<u32>(mh, self.off(MH, "form"));
            let entry = self.heap.get::<u32>(form, self.off(LF, "vmentry"));
            let m = self
                .member_method(entry)
                .ok_or_else(|| broken("a LambdaForm"))?;
            return Ok((m, false));
        }
        let mn = *args.last().expect("a MemberName") as Ref;
        let target = self
            .member_method(mn)
            .ok_or_else(|| broken("a MemberName"))?;
        let receiver = || args[0] as Ref;
        let m = match kind {
            Intrinsic::LinkToStatic => target,
            Intrinsic::LinkToSpecial => {
                if receiver() == 0 {
                    return Err(npe());
                }
                target
            }
            Intrinsic::LinkToVirtual => {
                if receiver() == 0 {
                    return Err(npe());
                }
                let i = self.heap.get::<i64>(mn, self.off(MN, "vmindex"));
                let rc = &self.classes[self.class_id_of(receiver())];
                match usize::try_from(i).ok().and_then(|i| rc.vtable().get(i)) {
                    Some(m) => *m,
                    None => target,
                }
            }
            Intrinsic::LinkToInterface => {
                if receiver() == 0 {
                    return Err(npe());
                }
                let i = self.heap.get::<i64>(mn, self.off(MN, "vmindex"));
                let clazz = self.heap.get::<u32>(mn, self.off(MN, "clazz"));
                let iface = self.class_of_mirror(clazz).unwrap_or(target.class);
                let rc = &self.classes[self.class_id_of(receiver())];
                let part = rc.itable().iter().find(|p| p.interface == iface);
                let found =
                    part.and_then(|p| p.methods.get(usize::try_from(i).ok()?));
                match found {
                    Some(m) => *m,
                    None => {
                        let msg = format!(
                            "Class {} does not implement the requested \
                             interface {}",
                            rc.name.replace('/', "."),
                            self.classes[iface].name.replace('/', ".")
                        );
                        let e = "java.lang.IncompatibleClassChangeError";
                        return Err(Abort::exception(e, msg));
                    }
                }
            }
            Intrinsic::LinkToNative => {
                return Err(Abort::unsupported(
                    "MethodHandle.linkToNative",
                    12,
                ));
            }
            Intrinsic::InvokeBasic => unreachable!("handled above"),
        };
        Ok((m, true))
    }

    // ---- MemberName resolution (MethodHandleNatives.resolve) ----

    /// The descriptor a MemberName's `type` stands for: a String already,
    /// a MethodType, or a Class (for a field).
    fn type_descriptor(&self, typ: Ref) -> Option<String> {
        if typ == 0 {
            return None;
        }
        let c = &self.classes[self.class_id_of(typ)];
        match c.name.as_str() {
            "java/lang/String" => Some(self.string(typ)),
            CLASS => Some(self.mirror_descriptor(typ)),
            MT => {
                let r = self.heap.get::<u32>(typ, self.off(MT, "rtype"));
                let ps = self.heap.get::<u32>(typ, self.off(MT, "ptypes"));
                let n = self.heap.get::<i32>(ps, object::LENGTH) as usize;
                let base = object::array_base(Kind::Ref);
                let mut d = String::from("(");
                for i in 0..n {
                    let p = self.heap.get::<u32>(ps, base + 4 * i);
                    d += &self.mirror_descriptor(p);
                }
                d.push(')');
                d += &self.mirror_descriptor(r);
                Some(d)
            }
            _ => None,
        }
    }

    /// `I`, `Ljava/lang/String;`, `[I` for a Class object.
    fn mirror_descriptor(&self, m: Ref) -> String {
        match self.class_of_mirror(m) {
            Some(id) => {
                let n = &self.classes[id].name;
                if n.starts_with('[') {
                    n.clone()
                } else {
                    format!("L{n};")
                }
            }
            None => self.primitive_of(m).unwrap_or('V').to_string(),
        }
    }

    /// MethodHandleNatives.resolve: fill in a MemberName that names a
    /// class, a name and a type with what it resolves to
    /// (MethodHandles::resolve_MemberName). Ok(0) when there is nothing
    /// to find and `speculative` asks not to throw.
    pub(crate) fn resolve_member_name(
        &mut self,
        mn: Ref,
        speculative: bool,
    ) -> Result<Ref, Abort> {
        if self.member_method(mn).is_some() {
            return Ok(mn); // resolved already
        }
        match self.resolve_member(mn) {
            Ok(Some(())) => Ok(mn),
            Ok(None) | Err(_) if speculative => Ok(0),
            Ok(None) => {
                let flags = self.heap.get::<i32>(mn, self.off(MN, "flags"));
                let (e, m) = if flags & IS_FIELD != 0 {
                    ("java.lang.NoSuchFieldError", "field resolution failed")
                } else {
                    ("java.lang.NoSuchMethodError", "method resolution failed")
                };
                Err(Abort::exception(e, m))
            }
            Err(e) => Err(e),
        }
    }

    fn resolve_member(&mut self, mn: Ref) -> Result<Option<()>, Abort> {
        let clazz = self.heap.get::<u32>(mn, self.off(MN, "clazz"));
        let name = self.heap.get::<u32>(mn, self.off(MN, "name"));
        let typ = self.heap.get::<u32>(mn, self.off(MN, "type"));
        let flags = self.heap.get::<i32>(mn, self.off(MN, "flags"));
        let ref_kind = (flags >> REF_SHIFT) & 0xf;
        if clazz == 0 || name == 0 || typ == 0 {
            let e = "java.lang.IllegalArgumentException";
            return Err(Abort::exception(e, "nothing to resolve"));
        }
        let Some(mut defc) = self.class_of_mirror(clazz) else {
            return Ok(None); // a primitive type has no members
        };
        if self.classes[defc].array.is_some() {
            defc = self.known("java/lang/Object");
        }
        self.link(defc)?;
        let name = self.string(name);
        let Some(desc) = self.type_descriptor(typ) else {
            return Ok(None);
        };
        if name == "<clinit>" {
            return Ok(None);
        }
        match flags & ALL_KINDS {
            IS_METHOD => {
                self.resolve_member_method(mn, defc, &name, &desc, ref_kind)
            }
            IS_CONSTRUCTOR => {
                let m = self.classes[defc].method("<init>", &desc).cloned();
                let Some(m) = m.filter(|_| name == "<init>") else {
                    return Ok(None);
                };
                self.set_member(
                    mn,
                    &m,
                    NONVIRTUAL,
                    m.class,
                    IS_CONSTRUCTOR,
                    REF_INVOKE_SPECIAL,
                )?;
                Ok(Some(()))
            }
            IS_FIELD => {
                let Some((owner, f)) = self.find_field(defc, &name, &desc)
                else {
                    return Ok(None);
                };
                let slot = self.classes[owner]
                    .fields
                    .iter()
                    .position(|x| std::ptr::eq(x, f))
                    .expect("a field of its class");
                let put =
                    ref_kind == REF_PUT_FIELD || ref_kind == REF_PUT_STATIC;
                self.set_field_member(mn, owner, slot, put)?;
                Ok(Some(()))
            }
            _ => {
                let e = "unrecognized MemberName format";
                Err(Abort::exception("java.lang.InternalError", e))
            }
        }
    }

    /// A MemberName for field `slot` of class `owner`, a getter or a
    /// setter (MethodHandles::init_field_MemberName): the offset in
    /// vmindex, the declaring class in clazz.
    fn set_field_member(
        &mut self,
        mn: Ref,
        owner: ClassId,
        slot: usize,
        put: bool,
    ) -> Result<(), Abort> {
        let k = self.classes[owner];
        let f = &k.fields[slot];
        let (access, offset, is_static) = (f.access, f.offset, f.is_static());
        let get = if is_static {
            REF_GET_STATIC
        } else {
            REF_GET_FIELD
        };
        let mut flags = i32::from(access & FIELD_MODIFIERS) | IS_FIELD;
        flags |= get << REF_SHIFT;
        if put {
            flags += (REF_PUT_FIELD - REF_GET_FIELD) << REF_SHIFT;
        }
        if access & access::FINAL != 0
            && (is_static || k.hidden.is_some() || crate::reflect::is_record(k))
        {
            flags |= TRUSTED_FINAL;
        }
        let owner_mirror = self.mirror(owner)?;
        self.heap.put::<i32>(mn, self.off(MN, "flags"), flags);
        self.heap.put_ref(mn, self.off(MN, "method"), 0);
        self.heap
            .put::<i64>(mn, self.off(MN, "vmindex"), offset as i64);
        self.heap.put_ref(mn, self.off(MN, "clazz"), owner_mirror);
        let desc = f.descriptor.clone();
        if desc.len() == 1 {
            let c = desc.chars().next().unwrap_or('V');
            let t = self.primitive_mirror(c)?;
            self.heap.put_ref(mn, self.off(MN, "type"), t);
        }
        Ok(())
    }

    /// MethodHandleNatives.init(MemberName, Object): a MemberName for a
    /// java.lang.reflect Method, Constructor or Field
    /// (MethodHandles::init_MemberName). A method is called the way a
    /// CallInfo for it says: directly if static (or private, or final),
    /// through the itable if its class is an interface, else through the
    /// vtable.
    pub(crate) fn init_member_name(
        &mut self,
        mn: Ref,
        target: Ref,
    ) -> Result<(), Abort> {
        let Some((c, slot)) = self.reflected(target) else {
            let e = "java.lang.InternalError";
            return Err(Abort::exception(e, "unrecognized reflection object"));
        };
        let kind = &self.classes[self.class_id_of(target)].name;
        if kind == "java/lang/reflect/Field" {
            return self.set_field_member(mn, c, slot, false);
        }
        self.link(c)?;
        let m = self.classes[c].methods[slot];
        if m.name == "<init>" {
            return self.set_member(
                mn,
                &m,
                NONVIRTUAL,
                m.class,
                IS_CONSTRUCTOR,
                REF_INVOKE_SPECIAL,
            );
        }
        let ref_kind = if m.is_static() {
            REF_INVOKE_STATIC
        } else if self.classes[c].is_interface() {
            REF_INVOKE_INTERFACE
        } else {
            REF_INVOKE_VIRTUAL
        };
        let (name, desc) = (m.name.clone(), m.descriptor.clone());
        self.resolve_member_method(mn, c, &name, &desc, ref_kind)?;
        Ok(())
    }

    /// Method resolution for a MemberName, and how the method is to be
    /// called (MethodHandles::init_method_MemberName): through the vtable
    /// (vmindex is the index), the itable, or directly.
    fn resolve_member_method(
        &mut self,
        mn: Ref,
        defc: ClassId,
        name: &str,
        desc: &str,
        ref_kind: i32,
    ) -> Result<Option<()>, Abort> {
        let polymorphic = ref_kind == REF_INVOKE_VIRTUAL
            || ref_kind == REF_INVOKE_SPECIAL
            || ref_kind == REF_INVOKE_STATIC;
        if polymorphic
            && let Some(m) = self.polymorphic_intrinsic(defc, name, desc)
        {
            let k = if m.is_static() {
                REF_INVOKE_STATIC
            } else {
                REF_INVOKE_SPECIAL
            };
            if (ref_kind == REF_INVOKE_STATIC) == m.is_static() {
                self.set_member(mn, &m, NONVIRTUAL, m.class, IS_METHOD, k)?;
                return Ok(Some(()));
            }
        }
        let interface = self.classes[defc].is_interface();
        let Some(m) = self.lookup_method(defc, name, desc, interface) else {
            return Ok(None);
        };
        self.link(m.class)?;
        let direct = |vm: &mut Vm, m: &MethodRef| {
            let k = if m.is_static() {
                REF_INVOKE_STATIC
            } else {
                REF_INVOKE_SPECIAL
            };
            vm.set_member(mn, m, NONVIRTUAL, m.class, IS_METHOD, k)
        };
        match ref_kind {
            REF_INVOKE_STATIC | REF_INVOKE_SPECIAL => {
                if (ref_kind == REF_INVOKE_STATIC) != m.is_static() {
                    return Ok(None);
                }
                direct(self, &m)?;
            }
            REF_INVOKE_INTERFACE | REF_INVOKE_VIRTUAL => {
                if m.is_static() {
                    return Ok(None);
                }
                let holder = &self.classes[m.class];
                let final_ = m.access & access::FINAL != 0
                    || holder.access() & access::FINAL != 0;
                if m.is_private() || (final_ && !holder.is_interface()) {
                    direct(self, &m)?;
                } else if holder.is_interface()
                    && ref_kind == REF_INVOKE_INTERFACE
                {
                    let i =
                        holder.itable_methods().position(|x| same_method(x, m));
                    let i = i.map_or(NONVIRTUAL, |i| i as i64);
                    self.set_member(
                        mn,
                        &m,
                        i,
                        m.class,
                        IS_METHOD,
                        REF_INVOKE_INTERFACE,
                    )?;
                } else {
                    // A vtable call. A method that only an interface
                    // declares sits where the named class put it.
                    let owner = if holder.is_interface() {
                        if self.classes[defc].is_interface() {
                            self.known("java/lang/Object")
                        } else {
                            defc
                        }
                    } else {
                        m.class
                    };
                    let vt = self.classes[owner].vtable();
                    let i = vt.iter().position(|x| {
                        x.name == m.name && x.descriptor == m.descriptor
                    });
                    let i = i.map_or(NONVIRTUAL, |i| i as i64);
                    self.set_member(
                        mn,
                        &m,
                        i,
                        owner,
                        IS_METHOD,
                        REF_INVOKE_VIRTUAL,
                    )?;
                }
            }
            _ => return Ok(None),
        }
        Ok(Some(()))
    }

    /// JVMS 5.4.3.3 and 5.4.3.4 by name and descriptor.
    fn lookup_method(
        &self,
        defc: ClassId,
        name: &str,
        desc: &str,
        interface: bool,
    ) -> Option<MethodRef> {
        let c = &self.classes[defc];
        if !interface {
            return self
                .find_method(defc, name, desc)
                .or_else(|| self.in_superinterfaces(c, name, desc));
        }
        if let Some(m) = c.method(name, desc) {
            return Some(*m);
        }
        let object = self.known("java/lang/Object");
        let public = self.classes[object]
            .method(name, desc)
            .filter(|m| m.access & access::PUBLIC != 0 && !m.is_static());
        public
            .cloned()
            .or_else(|| self.in_superinterfaces(c, name, desc))
    }

    fn set_member(
        &mut self,
        mn: Ref,
        m: &MethodRef,
        vmindex: i64,
        holder: ClassId,
        kind: i32,
        ref_kind: i32,
    ) -> Result<(), Abort> {
        let mut flags = i32::from(m.access & METHOD_MODIFIERS) | kind;
        flags |= ref_kind << REF_SHIFT;
        if m.caller_sensitive {
            flags |= CALLER_SENSITIVE;
        }
        let rmn = self.resolved_method_name(m)?;
        let holder = self.mirror(holder)?;
        self.heap.put::<i32>(mn, self.off(MN, "flags"), flags);
        self.heap.put_ref(mn, self.off(MN, "method"), rmn);
        self.heap.put::<i64>(mn, self.off(MN, "vmindex"), vmindex);
        self.heap.put_ref(mn, self.off(MN, "clazz"), holder);
        Ok(())
    }

    /// A MemberName for the method of a stack frame (chapter 20's
    /// StackWalker; java_lang_StackFrameInfo::set_method_and_bci), with
    /// a direct call's CallInfo, as HotSpot makes it.
    pub(crate) fn frame_member(
        &mut self,
        mn: Ref,
        m: crate::class::MethodRef,
    ) -> Result<(), Abort> {
        let (kind, ref_kind) = if m.name == "<init>" {
            (IS_CONSTRUCTOR, REF_INVOKE_SPECIAL)
        } else if m.is_static() {
            (IS_METHOD, REF_INVOKE_STATIC)
        } else {
            (IS_METHOD, REF_INVOKE_SPECIAL)
        };
        self.set_member(mn, &m, NONVIRTUAL, m.class, kind, ref_kind)
    }

    /// MethodHandleNatives.expand: fill in a MemberName's class, name and
    /// type from what the VM knows (MethodHandles::expand_MemberName).
    pub(crate) fn expand_member_name(&mut self, mn: Ref) -> Result<(), Abort> {
        let flags = self.heap.get::<i32>(mn, self.off(MN, "flags"));
        let at = |vm: &Vm, f| vm.heap.get::<u32>(mn, vm.off(MN, f));
        if flags & IS_FIELD != 0 {
            let clazz = at(self, "clazz");
            let Some(c) = self.class_of_mirror(clazz) else {
                let e = "nothing to expand (as field)";
                return Err(Abort::exception(
                    "java.lang.IllegalArgumentException",
                    e,
                ));
            };
            let offset = self.heap.get::<i64>(mn, self.off(MN, "vmindex"));
            let is_static = flags & i32::from(access::STATIC) != 0;
            let f = self.classes[c]
                .fields
                .iter()
                .find(|f| {
                    f.offset as i64 == offset && f.is_static() == is_static
                })
                .map(|f| (f.name.clone(), f.descriptor.clone()));
            let Some((name, desc)) = f else { return Ok(()) };
            if at(self, "name") == 0 {
                let s = self.intern(&name)?;
                self.heap.put_ref(mn, self.off(MN, "name"), s);
            }
            if at(self, "type") == 0 {
                let t = if desc.len() == 1 {
                    self.primitive_mirror(desc.chars().next().unwrap_or('V'))?
                } else {
                    self.new_string(&desc)?
                };
                self.heap.put_ref(mn, self.off(MN, "type"), t);
            }
            return Ok(());
        }
        let Some(m) = self.member_method(mn) else {
            let e = "nothing to expand";
            return Err(Abort::exception(
                "java.lang.IllegalArgumentException",
                e,
            ));
        };
        if at(self, "clazz") == 0 {
            let c = self.mirror(m.class)?;
            self.heap.put_ref(mn, self.off(MN, "clazz"), c);
        }
        if at(self, "name") == 0 {
            let s = self.intern(&m.name)?;
            self.heap.put_ref(mn, self.off(MN, "name"), s);
        }
        if at(self, "type") == 0 {
            let s = self.new_string(&m.descriptor)?;
            self.heap.put_ref(mn, self.off(MN, "type"), s);
        }
        Ok(())
    }

    /// MethodHandleNatives.getMemberVMInfo: {vmindex as a Long, and the
    /// class for a field or the MemberName itself for a method}.
    pub(crate) fn member_vm_info(
        &mut self,
        t: &mut Thread,
        mn: Ref,
    ) -> Result<Ref, Abort> {
        let vmindex = self.heap.get::<i64>(mn, self.off(MN, "vmindex"));
        let flags = self.heap.get::<i32>(mn, self.off(MN, "flags"));
        let index = self.box_value(t, Kind::Long, vmindex as u64)?;
        let second = if flags & IS_FIELD != 0 {
            self.heap.get::<u32>(mn, self.off(MN, "clazz"))
        } else {
            mn
        };
        self.new_ref_array("java/lang/Object", &[index, second])
    }

    /// The offset in a MemberName for a field (vmindex), checked.
    pub(crate) fn member_field_offset(
        &self,
        mn: Ref,
        want_static: bool,
    ) -> Result<i64, Abort> {
        let flags = self.heap.get::<i32>(mn, self.off(MN, "flags"));
        let is_static = flags & i32::from(access::STATIC) != 0;
        if flags & IS_FIELD == 0 || is_static != want_static {
            let e = if want_static {
                "static field required"
            } else {
                "non-static field required"
            };
            return Err(Abort::exception("java.lang.InternalError", e));
        }
        Ok(self.heap.get::<i64>(mn, self.off(MN, "vmindex")))
    }

    /// staticFieldBase: in HotSpot the class's mirror, whose tail holds
    /// the statics; in cortado the block that holds them (chapter 5).
    pub(crate) fn member_static_base(&self, mn: Ref) -> Result<Ref, Abort> {
        self.member_field_offset(mn, true)?;
        let clazz = self.heap.get::<u32>(mn, self.off(MN, "clazz"));
        let c = self.class_of_mirror(clazz).expect("a field's class");
        Ok(self.classes[c].statics.get())
    }

    // ---- constants and bootstrap methods ----

    /// A box of the JDK's wrapper class for `kind`, holding `bits`
    /// (java_lang_boxing_object::create: no valueOf, a new object).
    pub(crate) fn box_value(
        &mut self,
        t: &mut Thread,
        kind: Kind,
        bits: u64,
    ) -> Result<Ref, Abort> {
        let class = match kind {
            Kind::Boolean => "java/lang/Boolean",
            Kind::Byte => "java/lang/Byte",
            Kind::Char => "java/lang/Character",
            Kind::Short => "java/lang/Short",
            Kind::Int => "java/lang/Integer",
            Kind::Float => "java/lang/Float",
            Kind::Long => "java/lang/Long",
            Kind::Double => "java/lang/Double",
            Kind::Ref => unreachable!("references are not boxed"),
        };
        let id = self.load_with(Loader::Boot, class)?;
        self.initialize(t, id)?;
        let r = self.new_object(id)?;
        let (_, f) = self
            .find_field(id, "value", &kind.letter().to_string())
            .expect("value");
        let off = f.offset;
        object::store(&self.heap, r, off, kind, bits);
        Ok(r)
    }

    /// The value a box holds, as a slot.
    fn unbox(&self, b: Ref, kind: Kind) -> u64 {
        let id = self.class_id_of(b);
        let d = kind.letter().to_string();
        let (_, f) = self.find_field(id, "value", &d).expect("a box");
        object::load(&self.heap, b, f.offset, kind)
    }

    /// The Class object for a type of a descriptor, its class loaded by
    /// `loader`; void is `V`.
    fn type_mirror(
        &mut self,
        loader: Loader,
        t: Option<&FieldType>,
    ) -> Result<Ref, Abort> {
        let letter = match t {
            None => 'V',
            Some(FieldType::Boolean) => 'Z',
            Some(FieldType::Byte) => 'B',
            Some(FieldType::Char) => 'C',
            Some(FieldType::Short) => 'S',
            Some(FieldType::Int) => 'I',
            Some(FieldType::Long) => 'J',
            Some(FieldType::Float) => 'F',
            Some(FieldType::Double) => 'D',
            Some(FieldType::Object(n)) => {
                let id = self.load_with(loader, n)?;
                return self.mirror(id);
            }
            Some(a @ FieldType::Array(_)) => {
                let id = self.load_with(loader, &field_descriptor(a))?;
                return self.mirror(id);
            }
        };
        self.primitive_mirror(letter)
    }

    /// A MethodType for a method descriptor, made by the JDK
    /// (MethodHandleNatives.findMethodHandleType), as HotSpot's
    /// SystemDictionary::find_method_handle_type asks for it.
    pub(crate) fn method_type(
        &mut self,
        t: &mut Thread,
        loader: Loader,
        desc: &str,
    ) -> Result<Ref, Abort> {
        let Some(d) = descriptor::method(desc) else {
            let e = format!("bad method descriptor {desc}");
            return Err(Abort::exception("java.lang.InternalError", e));
        };
        let rtype = self.type_mirror(loader, d.ret.as_ref())?;
        let mut ptypes = Vec::new();
        for p in &d.params {
            ptypes.push(self.type_mirror(loader, Some(p))?);
        }
        let ptypes = self.new_ref_array(CLASS, &ptypes)?;
        let d = "(Ljava/lang/Class;[Ljava/lang/Class;)\
                 Ljava/lang/invoke/MethodType;";
        let args = [u64::from(rtype), u64::from(ptypes)];
        Ok(self.call_static(t, MHN, "findMethodHandleType", d, &args)? as Ref)
    }

    /// Resolves a loadable constant (JVMS 5.1, 4.4) to an object, as
    /// ldc of a MethodType, MethodHandle or dynamic constant and a
    /// bootstrap method's arguments need it; numbers are boxed.
    pub(crate) fn resolve_constant(
        &mut self,
        t: &mut Thread,
        cls: &ClassRef,
        index: u16,
    ) -> Result<Ref, Abort> {
        if let Some(Entry::Ref(r)) = cls.cache[usize::from(index)].get() {
            return Ok(r.get());
        }
        let pool = cls.pool();
        let c = pool.get(index).cloned();
        let r = match c {
            Some(Constant::Integer(v)) => {
                return self.box_value(t, Kind::Int, u64::from(v as u32));
            }
            Some(Constant::Float(v)) => {
                return self.box_value(t, Kind::Float, u64::from(v.to_bits()));
            }
            Some(Constant::Long(v)) => {
                return self.box_value(t, Kind::Long, v as u64);
            }
            Some(Constant::Double(v)) => {
                return self.box_value(t, Kind::Double, v.to_bits());
            }
            Some(Constant::String { utf8 }) => {
                let u = pool.utf8_entry(utf8).map(|u| u.units().into_owned());
                self.intern_units(&u.unwrap_or_default())?
            }
            Some(Constant::Class { .. }) => {
                let id = self.resolve_class(cls, index)?;
                self.mirror(id)?
            }
            Some(Constant::MethodType { descriptor }) => {
                let d = pool.utf8(descriptor).unwrap_or("").to_string();
                self.method_type(t, cls.loader, &d)?
            }
            Some(Constant::MethodHandle { kind, reference }) => {
                self.method_handle_constant(t, cls, kind, reference)?
            }
            Some(Constant::Dynamic {
                bootstrap,
                name_and_type,
            }) => {
                self.link_dynamic_constant(t, cls, bootstrap, name_and_type)?
            }
            _ => {
                let e = format!("constant pool index {index} is not loadable");
                return Err(Abort::exception("java.lang.VerifyError", e));
            }
        };
        let _ = cls.cache[usize::from(index)].set(Entry::Ref(r.into()));
        Ok(r)
    }

    /// JVMS 5.4.3.5: a MethodHandle constant, made by the JDK
    /// (MethodHandleNatives.linkMethodHandleConstant) from the class,
    /// name and type of the member it refers to.
    fn method_handle_constant(
        &mut self,
        t: &mut Thread,
        cls: &ClassRef,
        kind: u8,
        reference: u16,
    ) -> Result<Ref, Abort> {
        let Some((class, name, desc)) = cls.member_ref(reference) else {
            let e = format!("bad MethodHandle constant {reference}");
            return Err(Abort::exception("java.lang.VerifyError", e));
        };
        let (class, name, desc) =
            (class.to_string(), name.to_string(), desc.to_string());
        let defc = self.load_from(cls, &class)?;
        let defc = self.mirror(defc)?;
        let name = self.intern(&name)?;
        let typ = if desc.starts_with('(') {
            self.method_type(t, cls.loader, &desc)?
        } else {
            let f = descriptor::field(&desc);
            self.type_mirror(cls.loader, f.as_ref())?
        };
        let caller = self.mirror(cls.id)?;
        let d = "(Ljava/lang/Class;ILjava/lang/Class;Ljava/lang/String;\
                 Ljava/lang/Object;)Ljava/lang/invoke/MethodHandle;";
        let args = [
            u64::from(caller),
            u64::from(kind),
            u64::from(defc),
            u64::from(name),
            u64::from(typ),
        ];
        Ok(
            self.call_static(t, MHN, "linkMethodHandleConstant", d, &args)?
                as Ref,
        )
    }

    /// The bootstrap method of BootstrapMethods entry `i`, its static
    /// arguments resolved: null for none, the object itself for one, an
    /// Object[] for more (BootstrapInfo::resolve_args, which always
    /// pushes in cortado; HotSpot sometimes lets the JDK pull them).
    fn bootstrap(
        &mut self,
        t: &mut Thread,
        cls: &ClassRef,
        i: u16,
    ) -> Result<(Ref, Ref), Abort> {
        let file = cls.file.as_ref().expect("a class file");
        let entry = file.attributes.iter().find_map(|a| match a {
            Attribute::BootstrapMethods(v) => v.get(usize::from(i)).cloned(),
            _ => None,
        });
        let Some(entry) = entry else {
            let e = format!("no bootstrap method {i}");
            return Err(Abort::exception("java.lang.ClassFormatError", e));
        };
        let bsm = self.resolve_constant(t, cls, entry.method)?;
        let mut args = Vec::new();
        for &a in &entry.args {
            args.push(self.resolve_constant(t, cls, a)?);
        }
        let single = args.len() == 1
            && self.classes[self.class_id_of(args[0])].array.is_none();
        let args = match args.len() {
            0 => 0,
            _ if single => args[0],
            _ => self.new_ref_array("java/lang/Object", &args)?,
        };
        Ok((bsm, args))
    }

    /// JVMS 5.4.3.6, a call site: the JDK runs the bootstrap method and
    /// answers with an invoker method and its appendix
    /// (MethodHandleNatives.linkCallSite).
    pub(crate) fn link_call_site(
        &mut self,
        t: &mut Thread,
        cls: &ClassRef,
        index: u16,
    ) -> Result<Linked, Abort> {
        let Some(Constant::InvokeDynamic {
            bootstrap,
            name_and_type,
        }) = cls.pool().get(index).cloned()
        else {
            let e =
                format!("constant pool index {index} is not an InvokeDynamic");
            return Err(Abort::exception("java.lang.VerifyError", e));
        };
        let (name, desc) =
            cls.pool().name_and_type(name_and_type).unwrap_or(("", ""));
        let (name, desc) = (name.to_string(), desc.to_string());
        let start = std::time::Instant::now();
        let (bsm, args) = self.bootstrap(t, cls, bootstrap)?;
        let name = self.intern(&name)?;
        let typ = self.method_type(t, cls.loader, &desc)?;
        let caller = self.mirror(cls.id)?;
        let appendix = self.new_ref_array("java/lang/Object", &[0])?;
        let d = "(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;\
                 Ljava/lang/Object;Ljava/lang/Object;[Ljava/lang/Object;)\
                 Ljava/lang/invoke/MemberName;";
        let a = [caller, bsm, name, typ, args, appendix].map(u64::from);
        let mn = self.call_static(t, MHN, "linkCallSite", d, &a)? as Ref;
        let l = self.linked(mn, appendix)?;
        if self.trace.indy {
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            eprintln!(
                "[indy] {}.{} linked to {} in {ms:.1} ms",
                cls.name.replace('/', "."),
                self.string(name),
                l.invoker.full_name()
            );
        }
        Ok(l)
    }

    /// invokevirtual of a signature polymorphic method that is not an
    /// intrinsic (MethodHandle.invokeExact and invoke, VarHandle's
    /// methods): the JDK picks an invoker for the call site's descriptor
    /// (MethodHandleNatives.linkMethod), HotSpot's invokehandle.
    pub(crate) fn link_handle_call(
        &mut self,
        t: &mut Thread,
        cls: &ClassRef,
        index: u16,
    ) -> Result<Linked, Abort> {
        let Some((class, name, desc)) = cls.member_ref(index) else {
            let e = format!("constant pool index {index} is not a Methodref");
            return Err(Abort::exception("java.lang.VerifyError", e));
        };
        let (class, name, desc) =
            (class.to_string(), name.to_string(), desc.to_string());
        let defc = self.load_from(cls, &class)?;
        let defc = self.mirror(defc)?;
        let name = self.intern(&name)?;
        let typ = self.method_type(t, cls.loader, &desc)?;
        let caller = self.mirror(cls.id)?;
        let appendix = self.new_ref_array("java/lang/Object", &[0])?;
        let d = "(Ljava/lang/Class;ILjava/lang/Class;Ljava/lang/String;\
                 Ljava/lang/Object;[Ljava/lang/Object;)\
                 Ljava/lang/invoke/MemberName;";
        let a = [
            u64::from(caller),
            REF_INVOKE_VIRTUAL as u64,
            u64::from(defc),
            u64::from(name),
            u64::from(typ),
            u64::from(appendix),
        ];
        let mn = self.call_static(t, MHN, "linkMethod", d, &a)? as Ref;
        self.linked(mn, appendix)
    }

    fn linked(&self, mn: Ref, appendix: Ref) -> Result<Linked, Abort> {
        let invoker = self.member_method(mn).ok_or_else(|| {
            Abort::exception("java.lang.InternalError", "no invoker to link to")
        })?;
        let base = object::array_base(Kind::Ref);
        let appendix = self.heap.get::<u32>(appendix, base);
        Ok(Linked {
            invoker,
            appendix: appendix.into(),
        })
    }

    /// JVMS 5.4.3.6, a dynamically-computed constant (condy): the JDK runs
    /// the bootstrap method (MethodHandleNatives.linkDynamicConstant);
    /// a primitive comes back boxed.
    fn link_dynamic_constant(
        &mut self,
        t: &mut Thread,
        cls: &ClassRef,
        bootstrap: u16,
        nat: u16,
    ) -> Result<Ref, Abort> {
        let (name, desc) = cls.pool().name_and_type(nat).unwrap_or(("", ""));
        let (name, desc) = (name.to_string(), desc.to_string());
        if self.trace.indy {
            eprintln!(
                "[indy] linking constant {}.{name}:{desc}",
                cls.name.replace('/', ".")
            );
        }
        let (bsm, args) = self.bootstrap(t, cls, bootstrap)?;
        let name = self.intern(&name)?;
        let f = descriptor::field(&desc);
        let typ = self.type_mirror(cls.loader, f.as_ref())?;
        let caller = self.mirror(cls.id)?;
        let d = "(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;\
                 Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";
        let a = [caller, bsm, name, typ, args].map(u64::from);
        Ok(self.call_static(t, MHN, "linkDynamicConstant", d, &a)? as Ref)
    }

    /// What ldc pushes for a dynamic constant of descriptor `desc`: the
    /// object, or the primitive value in its box.
    pub(crate) fn constant_value(&self, desc: &str, r: Ref) -> (u64, usize) {
        let kind = match descriptor::field(desc) {
            Some(t @ (FieldType::Object(_) | FieldType::Array(_))) => {
                let _ = t;
                return (u64::from(r), 1);
            }
            Some(t) => Kind::of(&t),
            None => return (u64::from(r), 1),
        };
        (self.unbox(r, kind), kind.slots())
    }
}

/// The descriptor of a field type: `I`, `[I`, `Ljava/lang/String;`.
pub(crate) fn field_descriptor(t: &FieldType) -> String {
    match t {
        FieldType::Byte => "B".into(),
        FieldType::Char => "C".into(),
        FieldType::Double => "D".into(),
        FieldType::Float => "F".into(),
        FieldType::Int => "I".into(),
        FieldType::Long => "J".into(),
        FieldType::Short => "S".into(),
        FieldType::Boolean => "Z".into(),
        FieldType::Object(n) => format!("L{n};"),
        FieldType::Array(e) => format!("[{}", field_descriptor(e)),
    }
}

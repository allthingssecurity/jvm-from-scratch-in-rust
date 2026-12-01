//! Core reflection: the java.lang.reflect objects the VM makes for a
//! class's members (Class.getDeclaredMethods0 and friends), and the way
//! back from such an object to the member (MethodHandleNatives.init).
//!
//! Since JDK 18 (JEP 416) Method.invoke and Field.get are Java code on
//! top of method handles, chapter 11's machinery: the JDK turns a Method
//! into a MemberName with MethodHandleNatives.init and builds a direct
//! method handle around it. What the VM provides is what HotSpot's
//! reflection.cpp and jvm.cpp provide: the objects, filled in field by
//! field without running their constructors, and the reverse lookup by
//! class and slot.
use crate::abort::Abort;
use crate::class::{Class, ClassId, Method};
use crate::heap::Ref;
use crate::invoke::field_descriptor;
use crate::mirror::CLASS;
use crate::runtime::Vm;
use classfile::annotation;
use classfile::descriptor::{self, FieldType};
use classfile::{Attribute, access};
use std::rc::Rc;

const METHOD: &str = "java/lang/reflect/Method";
const CONSTRUCTOR: &str = "java/lang/reflect/Constructor";
const FIELD: &str = "java/lang/reflect/Field";

/// JVM_RECOGNIZED_METHOD_MODIFIERS and JVM_RECOGNIZED_FIELD_MODIFIERS.
const METHOD_MODIFIERS: u16 = 0x1dff;
const FIELD_MODIFIERS: u16 = 0x50df;

/// The RuntimeVisibleAnnotations, RuntimeVisibleParameterAnnotations and
/// AnnotationDefault of a member, as the bytes the JDK parses.
fn annotation_bytes(attrs: &[Attribute]) -> [Option<Vec<u8>>; 3] {
    let mut out = [None, None, None];
    for a in attrs {
        match a {
            Attribute::RuntimeVisibleAnnotations(v) => {
                out[0] = Some(annotation::write_annotations(v));
            }
            Attribute::RuntimeVisibleParameterAnnotations(v) => {
                out[1] = Some(annotation::write_parameter_annotations(v));
            }
            Attribute::AnnotationDefault(v) => {
                out[2] = Some(annotation::write_element_value(v));
            }
            _ => {}
        }
    }
    out
}

impl Vm {
    /// Class.getDeclaredMethods0 (`constructors` false) and
    /// getDeclaredConstructors0: one object per declared method, never
    /// the class initializer, only public ones if asked
    /// (JVM_GetClassDeclaredMethods, get_class_declared_methods_helper).
    /// The order is the class file's; HotSpot's is its own sorted order,
    /// and the JDK promises none.
    pub(crate) fn declared_methods(
        &mut self,
        mirror: Ref,
        public_only: bool,
        constructors: bool,
    ) -> Result<Ref, Abort> {
        let elem = if constructors { CONSTRUCTOR } else { METHOD };
        let Some(id) = self.class_of_mirror(mirror) else {
            return self.new_ref_array(elem, &[]);
        };
        if self.classes[id].array.is_some() {
            return self.new_ref_array(elem, &[]);
        }
        self.link(id)?;
        let c = self.classes[id].clone();
        let mut out = Vec::new();
        for (slot, m) in c.methods.iter().enumerate() {
            let init = m.name == "<init>";
            if m.name == "<clinit>"
                || init != constructors
                || (public_only && m.access & access::PUBLIC == 0)
            {
                continue;
            }
            out.push(self.method_object(&c, slot, m)?);
        }
        self.new_ref_array(elem, &out)
    }

    /// Class.getDeclaredFields0, without the fields the VM injected
    /// (JVM_GetClassDeclaredFields).
    pub(crate) fn declared_fields(
        &mut self,
        mirror: Ref,
        public_only: bool,
    ) -> Result<Ref, Abort> {
        let Some(id) = self.class_of_mirror(mirror) else {
            return self.new_ref_array(FIELD, &[]);
        };
        if self.classes[id].array.is_some() {
            return self.new_ref_array(FIELD, &[]);
        }
        self.link(id)?;
        let c = self.classes[id].clone();
        let mut out = Vec::new();
        for slot in 0..c.fields.len() {
            let f = &c.fields[slot];
            if f.injected || (public_only && f.access & access::PUBLIC == 0) {
                continue;
            }
            out.push(self.field_object(&c, slot)?);
        }
        self.new_ref_array(FIELD, &out)
    }

    /// The Class objects of a descriptor's parameter types and return
    /// type, their classes loaded (not initialized) by the declaring
    /// class's loader.
    fn signature_mirrors(
        &mut self,
        c: &Class,
        desc: &str,
    ) -> Result<(Ref, Ref), Abort> {
        let Some(d) = descriptor::method(desc) else {
            let e = format!("bad descriptor {desc}");
            return Err(Abort::exception("java.lang.InternalError", e));
        };
        let mut params = Vec::new();
        for p in &d.params {
            params.push(self.mirror_of_type(c, Some(p))?);
        }
        let ret = self.mirror_of_type(c, d.ret.as_ref())?;
        Ok((self.new_ref_array(CLASS, &params)?, ret))
    }

    /// The Class object of a field type (void for None).
    pub(crate) fn mirror_of_type(
        &mut self,
        c: &Class,
        t: Option<&FieldType>,
    ) -> Result<Ref, Abort> {
        let name = match t {
            None => return self.primitive_mirror('V'),
            Some(FieldType::Object(n)) => n.to_string(),
            Some(a @ FieldType::Array(_)) => field_descriptor(a),
            Some(p) => {
                let l = field_descriptor(p).chars().next().unwrap_or('V');
                return self.primitive_mirror(l);
            }
        };
        let id = self.load_from(c, &name)?;
        self.mirror(id)
    }

    /// The bytes of `v` as a byte[], or null.
    fn byte_array_of(&mut self, v: &Option<Vec<u8>>) -> Result<Ref, Abort> {
        match v {
            Some(b) => self.new_bytes(b),
            None => Ok(0),
        }
    }

    /// A Method or Constructor object for method `slot` of `c`
    /// (Reflection::new_method, new_constructor): its fields written
    /// directly, as HotSpot writes them.
    fn method_object(
        &mut self,
        c: &Rc<Class>,
        slot: usize,
        m: &Method,
    ) -> Result<Ref, Abort> {
        let ctor = m.name == "<init>";
        let class = if ctor { CONSTRUCTOR } else { METHOD };
        let (params, ret) = self.signature_mirrors(c, &m.descriptor)?;
        let file = c.file.as_ref().expect("a class with methods");
        let member = &file.methods[slot];
        let mut exceptions = Vec::new();
        let mut signature = 0;
        for a in &member.attributes {
            match a {
                Attribute::Exceptions(v) => {
                    for &i in v {
                        let n = file.pool.class_name(i).unwrap_or("");
                        let id = self.load_from(c, n)?;
                        exceptions.push(self.mirror(id)?);
                    }
                }
                Attribute::Signature(i) => {
                    let s = file.pool.utf8(*i).unwrap_or("").to_string();
                    signature = self.new_string(&s)?;
                }
                _ => {}
            }
        }
        let exceptions = self.new_ref_array(CLASS, &exceptions)?;
        let [annotations, params_ann, default] =
            annotation_bytes(&member.attributes);
        let id = self.known(class);
        self.link(id)?;
        let o = self.new_object(id)?;
        let holder = self.mirror(c.id)?;
        let refs = [
            ("clazz", holder),
            ("parameterTypes", params),
            ("exceptionTypes", exceptions),
            ("signature", signature),
            ("annotations", self.byte_array_of(&annotations)?),
            ("parameterAnnotations", self.byte_array_of(&params_ann)?),
        ];
        for (f, v) in refs {
            self.heap.put::<u32>(o, self.off(class, f), v);
        }
        if !ctor {
            let name = self.intern(&m.name)?;
            let d = self.byte_array_of(&default)?;
            self.heap.put::<u32>(o, self.off(METHOD, "name"), name);
            self.heap.put::<u32>(o, self.off(METHOD, "returnType"), ret);
            self.heap
                .put::<u32>(o, self.off(METHOD, "annotationDefault"), d);
        }
        let mods = i32::from(m.access & METHOD_MODIFIERS);
        self.heap.put::<i32>(o, self.off(class, "modifiers"), mods);
        self.heap
            .put::<i32>(o, self.off(class, "slot"), slot as i32);
        Ok(o)
    }

    /// A Field object for field `slot` of `c` (Reflection::new_field).
    fn field_object(
        &mut self,
        c: &Rc<Class>,
        slot: usize,
    ) -> Result<Ref, Abort> {
        let f = &c.fields[slot];
        let t = descriptor::field(&f.descriptor);
        let typ = self.mirror_of_type(c, t.as_ref())?;
        let file = c.file.as_ref().expect("a class with fields");
        let member = &file.fields[slot];
        let mut signature = 0;
        for a in &member.attributes {
            if let Attribute::Signature(i) = a {
                let s = file.pool.utf8(*i).unwrap_or("").to_string();
                signature = self.new_string(&s)?;
            }
        }
        let [annotations, _, _] = annotation_bytes(&member.attributes);
        let id = self.known(FIELD);
        self.link(id)?;
        let o = self.new_object(id)?;
        let holder = self.mirror(c.id)?;
        let name = self.intern(&f.name)?;
        let annotations = self.byte_array_of(&annotations)?;
        let refs = [
            ("clazz", holder),
            ("name", name),
            ("type", typ),
            ("signature", signature),
            ("annotations", annotations),
        ];
        for (k, v) in refs {
            self.heap.put::<u32>(o, self.off(FIELD, k), v);
        }
        let mods = i32::from(f.access & FIELD_MODIFIERS);
        self.heap.put::<i32>(o, self.off(FIELD, "modifiers"), mods);
        self.heap
            .put::<i32>(o, self.off(FIELD, "slot"), slot as i32);
        let trusted = f.access & access::FINAL != 0
            && (f.is_static() || c.hidden.is_some() || is_record(c));
        self.heap
            .put::<u8>(o, self.off(FIELD, "trustedFinal"), trusted as u8);
        Ok(o)
    }

    /// The class and slot a Method, Constructor or Field object names.
    pub(crate) fn reflected(&self, o: Ref) -> Option<(ClassId, usize)> {
        let name = &self.classes[self.class_id_of(o)].name;
        let class = match name.as_str() {
            METHOD => METHOD,
            CONSTRUCTOR => CONSTRUCTOR,
            FIELD => FIELD,
            _ => return None,
        };
        let holder = self.heap.get::<u32>(o, self.off(class, "clazz"));
        let slot = self.heap.get::<i32>(o, self.off(class, "slot"));
        Some((self.class_of_mirror(holder)?, slot as usize))
    }

    /// A class's RuntimeVisibleAnnotations, for Class.getRawAnnotations.
    pub(crate) fn class_annotations(
        &mut self,
        mirror: Ref,
    ) -> Result<Ref, Abort> {
        let Some(id) = self.class_of_mirror(mirror) else {
            return Ok(0);
        };
        let Some(f) = self.classes[id].file.as_ref() else {
            return Ok(0);
        };
        let [a, _, _] = annotation_bytes(&f.attributes);
        self.byte_array_of(&a)
    }
}

/// Whether a class is a record (it has a Record attribute).
pub(crate) fn is_record(c: &Class) -> bool {
    c.file.as_ref().is_some_and(|f| {
        f.attributes
            .iter()
            .any(|a| matches!(a, Attribute::Record(_)))
    })
}

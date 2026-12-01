//! The class, its constant pool, fields and methods, printed as
//! `javap -v -p` prints them (com.sun.tools.javap.ClassWriter and
//! ConstantWriter in the JDK).
use crate::out::Out;
use crate::signature::{self, Type};
use classfile::jfmt;
use classfile::{Attribute, ClassFile, Constant, Member, access, descriptor};

pub struct Javap<'a> {
    pub cf: &'a ClassFile,
    pub out: Out,
}

/// Modifier words and flag names, in javap's order
/// (com.sun.tools.classfile.AccessFlags).
const CLASS_MODIFIERS: &[(u16, &str)] = &[
    (access::PUBLIC, "public"),
    (access::FINAL, "final"),
    (access::ABSTRACT, "abstract"),
];
const INNER_MODIFIERS: &[(u16, &str)] = &[
    (access::PUBLIC, "public"),
    (access::PRIVATE, "private"),
    (access::PROTECTED, "protected"),
    (access::STATIC, "static"),
    (access::FINAL, "final"),
    (access::ABSTRACT, "abstract"),
];
const FIELD_MODIFIERS: &[(u16, &str)] = &[
    (access::PUBLIC, "public"),
    (access::PRIVATE, "private"),
    (access::PROTECTED, "protected"),
    (access::STATIC, "static"),
    (access::FINAL, "final"),
    (access::VOLATILE, "volatile"),
    (access::TRANSIENT, "transient"),
];
const METHOD_MODIFIERS: &[(u16, &str)] = &[
    (access::PUBLIC, "public"),
    (access::PRIVATE, "private"),
    (access::PROTECTED, "protected"),
    (access::STATIC, "static"),
    (access::FINAL, "final"),
    (access::SYNCHRONIZED, "synchronized"),
    (access::NATIVE, "native"),
    (access::ABSTRACT, "abstract"),
    (access::STRICT, "strictfp"),
];
const CLASS_FLAGS: &[(u16, &str)] = &[
    (access::PUBLIC, "ACC_PUBLIC"),
    (access::FINAL, "ACC_FINAL"),
    (access::SUPER, "ACC_SUPER"),
    (access::INTERFACE, "ACC_INTERFACE"),
    (access::ABSTRACT, "ACC_ABSTRACT"),
    (access::SYNTHETIC, "ACC_SYNTHETIC"),
    (access::ANNOTATION, "ACC_ANNOTATION"),
    (access::ENUM, "ACC_ENUM"),
    (access::MODULE, "ACC_MODULE"),
];
const FIELD_FLAGS: &[(u16, &str)] = &[
    (access::PUBLIC, "ACC_PUBLIC"),
    (access::PRIVATE, "ACC_PRIVATE"),
    (access::PROTECTED, "ACC_PROTECTED"),
    (access::STATIC, "ACC_STATIC"),
    (access::FINAL, "ACC_FINAL"),
    (access::VOLATILE, "ACC_VOLATILE"),
    (access::TRANSIENT, "ACC_TRANSIENT"),
    (access::SYNTHETIC, "ACC_SYNTHETIC"),
    (access::ENUM, "ACC_ENUM"),
];
const METHOD_FLAGS: &[(u16, &str)] = &[
    (access::PUBLIC, "ACC_PUBLIC"),
    (access::PRIVATE, "ACC_PRIVATE"),
    (access::PROTECTED, "ACC_PROTECTED"),
    (access::STATIC, "ACC_STATIC"),
    (access::FINAL, "ACC_FINAL"),
    (access::SYNCHRONIZED, "ACC_SYNCHRONIZED"),
    (access::BRIDGE, "ACC_BRIDGE"),
    (access::VARARGS, "ACC_VARARGS"),
    (access::NATIVE, "ACC_NATIVE"),
    (access::ABSTRACT, "ACC_ABSTRACT"),
    (access::STRICT, "ACC_STRICT"),
    (access::SYNTHETIC, "ACC_SYNTHETIC"),
];

pub fn modifiers(
    flags: u16,
    table: &[(u16, &'static str)],
) -> Vec<&'static str> {
    table
        .iter()
        .filter(|(b, _)| flags & b != 0)
        .map(|&(_, n)| n)
        .collect()
}

pub fn inner_modifiers(flags: u16) -> Vec<&'static str> {
    // An interface is abstract by definition; javap does not say so.
    let f = if flags & access::INTERFACE != 0 {
        flags & !access::ABSTRACT
    } else {
        flags
    };
    modifiers(f, INNER_MODIFIERS)
}

/// "flags: (0x0021) ACC_PUBLIC, ACC_SUPER", with unnamed bits in hex.
fn flags_line(flags: u16, table: &[(u16, &str)]) -> String {
    let mut names = Vec::new();
    let mut left = flags;
    for &(bit, name) in table {
        if left & bit != 0 {
            names.push(name.to_string());
            left &= !bit;
        }
    }
    while left != 0 {
        let bit = 1u16 << (15 - left.leading_zeros());
        names.push(format!("0x{bit:x}"));
        left &= !bit;
    }
    format!("flags: (0x{flags:04x}) {}", names.join(", "))
}

fn dots(s: &str) -> String {
    s.replace('/', ".")
}

fn signature_of(attrs: &[Attribute]) -> Option<u16> {
    attrs.iter().find_map(|a| match a {
        Attribute::Signature(i) => Some(*i),
        _ => None,
    })
}

impl<'a> Javap<'a> {
    pub fn new(cf: &'a ClassFile) -> Self {
        Javap {
            cf,
            out: Out::default(),
        }
    }

    pub fn utf8(&self, i: u16) -> &str {
        self.cf.pool.utf8(i).unwrap_or("???")
    }

    /// javap's stringValue: how a constant reads inside a comment.
    pub fn string_value(&self, i: u16) -> String {
        let pool = &self.cf.pool;
        let Some(c) = pool.get(i) else {
            return "???".into();
        };
        let class =
            |i: u16| jfmt::check_name(pool.class_name(i).unwrap_or("???"));
        let nat = |i: u16| match pool.name_and_type(i) {
            Some((n, d)) => format!("{}:{d}", jfmt::check_name(n)),
            None => "???".into(),
        };
        match *c {
            Constant::Utf8(ref u) => jfmt::utf8(&u.units()),
            Constant::Integer(v) => v.to_string(),
            Constant::Float(v) => format!("{}f", jfmt::float(v)),
            Constant::Long(v) => format!("{v}l"),
            Constant::Double(v) => format!("{}d", jfmt::double(v)),
            Constant::Class { .. } => class(i),
            Constant::String { utf8 } => self.string_value(utf8),
            Constant::Fieldref {
                class: c,
                name_and_type: n,
            }
            | Constant::Methodref {
                class: c,
                name_and_type: n,
            }
            | Constant::InterfaceMethodref {
                class: c,
                name_and_type: n,
            } => format!("{}.{}", class(c), nat(n)),
            Constant::NameAndType { .. } => nat(i),
            Constant::MethodHandle { kind, reference } => {
                format!("{} {}", ref_kind(kind), self.string_value(reference))
            }
            Constant::MethodType { descriptor } => {
                self.utf8(descriptor).to_string()
            }
            Constant::Dynamic {
                bootstrap,
                name_and_type,
            }
            | Constant::InvokeDynamic {
                bootstrap,
                name_and_type,
            } => format!("#{bootstrap}:{}", nat(name_and_type)),
            Constant::Module { name } | Constant::Package { name } => {
                jfmt::check_name(self.utf8(name))
            }
            Constant::Unusable => "???".into(),
        }
    }

    /// javap's ConstantWriter.write: a tag word and the value, with
    /// references into this class shortened to name and type.
    pub fn constant(&self, i: u16) -> String {
        if i == 0 {
            return "#0".into();
        }
        let Some(c) = self.cf.pool.get(i) else {
            return format!("#{i}");
        };
        let tag = match c {
            Constant::Utf8(_) => "Utf8",
            Constant::Integer(_) => "int",
            Constant::Float(_) => "float",
            Constant::Long(_) => "long",
            Constant::Double(_) => "double",
            Constant::Class { .. } => "class",
            Constant::String { .. } => "String",
            Constant::Fieldref { .. } => "Field",
            Constant::MethodHandle { .. } => "MethodHandle",
            Constant::MethodType { .. } => "MethodType",
            Constant::Methodref { .. } => "Method",
            Constant::InterfaceMethodref { .. } => "InterfaceMethod",
            Constant::InvokeDynamic { .. } => "InvokeDynamic",
            Constant::Dynamic { .. } => "Dynamic",
            Constant::NameAndType { .. } => "NameAndType",
            Constant::Module { .. } => "(unknown tag 19)",
            Constant::Package { .. } => "(unknown tag 20)",
            Constant::Unusable => "???",
        };
        let shown = match *c {
            Constant::Fieldref {
                class,
                name_and_type,
            }
            | Constant::Methodref {
                class,
                name_and_type,
            }
            | Constant::InterfaceMethodref {
                class,
                name_and_type,
            } if class == self.cf.this_class => name_and_type,
            _ => i,
        };
        format!("{tag} {}", self.string_value(shown))
    }

    pub fn class(&mut self) {
        let cf = self.cf;
        let o = &mut self.out;
        for m in modifiers(class_modifier_bits(cf.access), CLASS_MODIFIERS) {
            o.print(m);
            o.print(" ");
        }
        o.print(if cf.is_interface() {
            "interface "
        } else {
            "class "
        });
        o.print(&dots(cf.name()));
        let sig =
            signature_of(&cf.attributes).map(|i| self.utf8(i).to_string());
        let o = &mut self.out;
        match sig.as_deref().map(signature::parse) {
            Some(Some(t)) => {
                o.print(&signature::class_sig(&t, cf.is_interface()))
            }
            Some(None) => o.print("???"),
            None => {
                if !cf.is_interface()
                    && let Some(s) = cf.super_name()
                    && s != "java/lang/Object"
                {
                    o.print(" extends ");
                    o.print(&dots(s));
                }
                for (k, &i) in cf.interfaces.iter().enumerate() {
                    o.print(match (k, cf.is_interface()) {
                        (0, false) => " implements ",
                        (0, true) => " extends ",
                        _ => ",",
                    });
                    o.print(&dots(cf.pool.class_name(i).unwrap_or("???")));
                }
            }
        }
        o.println();
        o.indent(1);
        o.line(&format!("minor version: {}", cf.minor));
        o.line(&format!("major version: {}", cf.major));
        o.print(&flags_line(cf.access, CLASS_FLAGS));
        o.print("\n");
        for (label, i) in [
            ("this_class", cf.this_class),
            ("super_class", cf.super_class),
        ] {
            self.out.print(&format!("{label}: #{i}"));
            if i != 0 {
                let v = self.string_value(i);
                self.out.tab();
                self.out.print(&format!("// {v}"));
            }
            self.out.println();
        }
        let o = &mut self.out;
        o.line(&format!(
            "interfaces: {}, fields: {}, methods: {}, attributes: {}",
            cf.interfaces.len(),
            cf.fields.len(),
            cf.methods.len(),
            cf.attributes.len()
        ));
        o.indent(-1);
        self.constant_pool();
        self.out.line("{");
        self.out.indent(1);
        for f in &cf.fields {
            self.field(f);
        }
        for m in &cf.methods {
            self.method(m);
        }
        self.out.set_pending_newline(false);
        self.out.indent(-1);
        self.out.line("}");
        self.attributes(&cf.attributes, None);
    }

    fn constant_pool(&mut self) {
        let pool = &self.cf.pool;
        self.out.line("Constant pool:");
        self.out.indent(1);
        let width = pool.count().to_string().len() + 1;
        for (i, c) in pool.iter() {
            let (tag, refs) = match *c {
                Constant::Utf8(_) => ("Utf8", None),
                Constant::Integer(_) => ("Integer", None),
                Constant::Float(_) => ("Float", None),
                Constant::Long(_) => ("Long", None),
                Constant::Double(_) => ("Double", None),
                Constant::Class { name } => ("Class", Some(format!("#{name}"))),
                Constant::String { utf8 } => {
                    ("String", Some(format!("#{utf8}")))
                }
                Constant::Fieldref {
                    class,
                    name_and_type,
                } => ("Fieldref", Some(format!("#{class}.#{name_and_type}"))),
                Constant::Methodref {
                    class,
                    name_and_type,
                } => ("Methodref", Some(format!("#{class}.#{name_and_type}"))),
                Constant::InterfaceMethodref {
                    class,
                    name_and_type,
                } => (
                    "InterfaceMethodref",
                    Some(format!("#{class}.#{name_and_type}")),
                ),
                Constant::NameAndType { name, descriptor } => {
                    ("NameAndType", Some(format!("#{name}:#{descriptor}")))
                }
                Constant::MethodHandle { kind, reference } => {
                    ("MethodHandle", Some(format!("{kind}:#{reference}")))
                }
                Constant::MethodType { descriptor } => {
                    ("MethodType", Some(format!("#{descriptor}")))
                }
                Constant::Dynamic {
                    bootstrap,
                    name_and_type,
                } => {
                    ("Dynamic", Some(format!("#{bootstrap}:#{name_and_type}")))
                }
                Constant::InvokeDynamic {
                    bootstrap,
                    name_and_type,
                } => (
                    "InvokeDynamic",
                    Some(format!("#{bootstrap}:#{name_and_type}")),
                ),
                Constant::Module { name } => {
                    ("Module", Some(format!("#{name}")))
                }
                Constant::Package { name } => {
                    ("Package", Some(format!("#{name}")))
                }
                Constant::Unusable => continue,
            };
            let v = self.string_value(i);
            let o = &mut self.out;
            o.print(&format!("{:>width$}", format!("#{i}")));
            o.print(&format!(" = {tag:<18} "));
            match refs {
                None => o.line(&v),
                Some(r) => {
                    o.print(&r);
                    o.tab();
                    // MethodType's comment has two spaces, as in javap.
                    let gap = if tag == "MethodType" { "  " } else { " " };
                    o.line(&format!("//{gap}{v}"));
                }
            }
        }
        self.out.indent(-1);
    }

    /// A field's or record component's type: its generic signature if it
    /// has one, else its descriptor.
    pub fn field_type(&self, desc: u16, attrs: &[Attribute]) -> String {
        if let Some(t) =
            signature_of(attrs).and_then(|i| signature::parse(self.utf8(i)))
        {
            return dots(&t.to_string());
        }
        match descriptor::field(self.utf8(desc)) {
            Some(t) => t.to_string(),
            None => "???".into(),
        }
    }

    fn field(&mut self, f: &Member) {
        let ty = self.field_type(f.descriptor, &f.attributes);
        let o = &mut self.out;
        for m in modifiers(f.access, FIELD_MODIFIERS) {
            o.print(m);
            o.print(" ");
        }
        o.print(&ty);
        o.print(" ");
        o.print(self.cf.pool.utf8(f.name).unwrap_or("???"));
        o.print(";");
        o.println();
        o.indent(1);
        o.line(&format!(
            "descriptor: {}",
            self.cf.pool.utf8(f.descriptor).unwrap_or("???")
        ));
        o.print(&flags_line(f.access, FIELD_FLAGS));
        o.print("\n");
        self.attributes(&f.attributes, None);
        self.out.indent(-1);
        self.out.println();
    }

    fn method(&mut self, m: &Member) {
        let cf = self.cf;
        let name = self.utf8(m.name).to_string();
        let desc = self.utf8(m.descriptor).to_string();
        let sig = signature_of(&m.attributes)
            .and_then(|i| signature::parse(self.utf8(i)))
            .filter(|t| matches!(t, Type::Method { .. }));
        let mut mods = modifiers(m.access, METHOD_MODIFIERS);
        // ClassWriter.writeMethod: a non-abstract, non-static, non-private
        // interface method in a version 52+ class is a default method.
        if cf.is_interface()
            && m.access & access::ABSTRACT == 0
            && name != "<clinit>"
            && cf.major >= 52
            && m.access & (access::STATIC | access::PRIVATE) == 0
        {
            mods.push("default");
        }
        let (type_params, params, ret, throws) = match &sig {
            Some(Type::Method {
                type_params,
                params,
                ret,
                throws,
            }) => {
                let tp = if type_params.is_empty() {
                    String::new()
                } else {
                    let v: Vec<_> = type_params
                        .iter()
                        .map(|t| dots(&t.to_string()))
                        .collect();
                    format!("<{}> ", v.join(", "))
                };
                let p: Vec<_> = params.iter().map(|t| t.to_string()).collect();
                let throws: Vec<_> =
                    throws.iter().map(|t| t.to_string()).collect();
                (tp, format!("({})", p.join(", ")), ret.to_string(), throws)
            }
            _ => match descriptor::method(&desc) {
                Some(d) => {
                    let p: Vec<_> =
                        d.params.iter().map(|t| t.to_string()).collect();
                    let r = d.ret.map_or("void".to_string(), |t| t.to_string());
                    (
                        String::new(),
                        format!("({})", p.join(", ")),
                        r,
                        Vec::new(),
                    )
                }
                None => (String::new(), "???".into(), "???".into(), Vec::new()),
            },
        };
        // ClassWriter.adjustVarargs: the last [] becomes ...
        let params = if m.access & access::VARARGS != 0 {
            match params.rfind("[]") {
                Some(i) if i > 0 => {
                    format!("{}...{}", &params[..i], &params[i + 2..])
                }
                _ => params,
            }
        } else {
            params
        };
        let o = &mut self.out;
        for word in mods {
            o.print(word);
            o.print(" ");
        }
        o.print(&type_params);
        match name.as_str() {
            "<init>" => {
                o.print(&dots(cf.name()));
                o.print(&dots(&params));
            }
            "<clinit>" => o.print("{}"),
            _ => {
                o.print(&dots(&ret));
                o.print(" ");
                o.print(&name);
                o.print(&dots(&params));
            }
        }
        let exceptions = m.attributes.iter().find_map(|a| match a {
            Attribute::Exceptions(v) => Some(v),
            _ => None,
        });
        if let Some(ex) = exceptions {
            self.out.print(" throws ");
            if !throws.is_empty() {
                // javap prints a generic throws list unconverted.
                self.out.print(&throws.join(", "));
            } else {
                let names: Vec<_> = ex
                    .iter()
                    .map(|&i| dots(cf.pool.class_name(i).unwrap_or("???")))
                    .collect();
                self.out.print(&names.join(", "));
            }
        }
        let o = &mut self.out;
        o.line(";");
        o.indent(1);
        o.line(&format!("descriptor: {desc}"));
        o.print(&flags_line(m.access, METHOD_FLAGS));
        o.print("\n");
        self.attributes(&m.attributes, Some(m));
        self.out.indent(-1);
        self.out.set_pending_newline(true);
    }
}

/// AccessFlags.getClassModifiers: an interface is not called abstract.
fn class_modifier_bits(flags: u16) -> u16 {
    if flags & access::INTERFACE != 0 {
        flags & !access::ABSTRACT
    } else {
        flags
    }
}

pub fn ref_kind(kind: u8) -> &'static str {
    match kind {
        1 => "REF_getField",
        2 => "REF_getStatic",
        3 => "REF_putField",
        4 => "REF_putStatic",
        5 => "REF_invokeVirtual",
        6 => "REF_invokeStatic",
        7 => "REF_invokeSpecial",
        8 => "REF_newInvokeSpecial",
        9 => "REF_invokeInterface",
        _ => "???",
    }
}

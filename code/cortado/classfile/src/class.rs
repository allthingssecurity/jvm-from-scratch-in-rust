//! The ClassFile structure (JVMS 4.1), its fields and methods (4.5, 4.6).
use crate::MAGIC;
use crate::attribute::{self, Attribute};
use crate::constant::{self as cp, Constant, ConstantPool};
use crate::descriptor;
use crate::error::{Error, Reason, Result};
use crate::reader::Reader;

/// Access flags (JVMS Tables 4.1-B, 4.5-A, 4.6-A). Some bits mean
/// different things for classes, fields and methods.
pub mod access {
    pub const PUBLIC: u16 = 0x0001;
    pub const PRIVATE: u16 = 0x0002;
    pub const PROTECTED: u16 = 0x0004;
    pub const STATIC: u16 = 0x0008;
    pub const FINAL: u16 = 0x0010;
    pub const SUPER: u16 = 0x0020; // class
    pub const SYNCHRONIZED: u16 = 0x0020; // method
    pub const VOLATILE: u16 = 0x0040; // field
    pub const BRIDGE: u16 = 0x0040; // method
    pub const TRANSIENT: u16 = 0x0080; // field
    pub const VARARGS: u16 = 0x0080; // method
    pub const NATIVE: u16 = 0x0100;
    pub const INTERFACE: u16 = 0x0200;
    pub const ABSTRACT: u16 = 0x0400;
    pub const STRICT: u16 = 0x0800;
    pub const SYNTHETIC: u16 = 0x1000;
    pub const ANNOTATION: u16 = 0x2000;
    pub const ENUM: u16 = 0x4000;
    pub const MODULE: u16 = 0x8000; // class
    pub const MANDATED: u16 = 0x8000; // parameter
}

/// A field_info or method_info: the two have the same shape.
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub access: u16,
    pub name: u16,
    pub descriptor: u16,
    pub attributes: Vec<Attribute>,
}

#[derive(Debug, Clone)]
pub struct ClassFile {
    pub minor: u16,
    pub major: u16,
    pub pool: ConstantPool,
    pub access: u16,
    pub this_class: u16,
    /// 0 only for java.lang.Object (and module-info).
    pub super_class: u16,
    pub interfaces: Vec<u16>,
    pub fields: Vec<Member>,
    pub methods: Vec<Member>,
    pub attributes: Vec<Attribute>,
}

/// The newest class file version this JVM implements: Java 21.
pub const MAX_MAJOR: u16 = 65;

impl ClassFile {
    /// Parses a whole class file. Every byte is accounted for: a file that
    /// ends early or has bytes left over is an error.
    pub fn parse(bytes: &[u8]) -> Result<ClassFile> {
        let mut r = Reader::new(bytes);
        let magic = r.u4()?;
        if magic != MAGIC {
            return Err(Error::new(0, Reason::BadMagic(magic)));
        }
        let minor = r.u2()?;
        let major = r.u2()?;
        // JVMS 4.1: 45 to 65 for Java SE 21; from 56 on, a minor version
        // is 0 or 65535 (preview features).
        let minor_ok = major < 56 || minor == 0 || minor == 0xffff;
        if !(45..=MAX_MAJOR).contains(&major) || !minor_ok {
            let reason = Reason::UnsupportedVersion { major, minor };
            return Err(Error::new(4, reason));
        }
        let pool = ConstantPool::parse(&mut r)?;
        let access = r.u2()?;
        let this_class = r.index(&pool, cp::CLASS)?;
        let super_class = r.index(&pool, cp::CLASS.or_zero())?;
        let interfaces = r.indexes(&pool, cp::CLASS)?;
        let fields = members(&mut r, &pool, false)?;
        let methods = members(&mut r, &pool, true)?;
        let attributes = attribute::parse_all(&mut r, &pool, 0)?;
        r.finish()?;
        let class = ClassFile {
            minor,
            major,
            pool,
            access,
            this_class,
            super_class,
            interfaces,
            fields,
            methods,
            attributes,
        };
        class.check_bootstrap_indexes()?;
        Ok(class)
    }

    /// This class's name in internal form (`java/lang/String`).
    pub fn name(&self) -> &str {
        self.pool.class_name(self.this_class).unwrap_or("")
    }

    pub fn super_name(&self) -> Option<&str> {
        self.pool.class_name(self.super_class)
    }

    pub fn is_interface(&self) -> bool {
        self.access & access::INTERFACE != 0
    }

    pub fn bootstrap_methods(&self) -> &[attribute::BootstrapMethod] {
        self.attributes
            .iter()
            .find_map(|a| match a {
                Attribute::BootstrapMethods(v) => Some(&v[..]),
                _ => None,
            })
            .unwrap_or(&[])
    }

    /// JVMS 4.4.10: the bootstrap index of every Dynamic and InvokeDynamic
    /// constant must name an entry of the BootstrapMethods attribute,
    /// which comes at the end of the file.
    fn check_bootstrap_indexes(&self) -> Result<()> {
        let count = self.bootstrap_methods().len();
        for (i, c) in self.pool.iter() {
            if let Constant::Dynamic { bootstrap, .. }
            | Constant::InvokeDynamic { bootstrap, .. } = c
                && usize::from(*bootstrap) >= count
            {
                let e = Reason::Invalid("bootstrap method index out of range");
                return Err(Error::new(self.pool.offset(i), e));
            }
        }
        Ok(())
    }
}

/// fields_count and the fields, or methods_count and the methods.
fn members(
    r: &mut Reader,
    pool: &ConstantPool,
    methods: bool,
) -> Result<Vec<Member>> {
    let n = r.u2()?;
    let mut v = Vec::with_capacity(usize::from(n));
    for _ in 0..n {
        let access = r.u2()?;
        let name = r.index(pool, cp::UTF8)?;
        let desc_at = r.offset();
        let descriptor = r.index(pool, cp::UTF8)?;
        let text = pool.utf8(descriptor).unwrap_or("");
        // JVMS 4.3.3: with `this`, the parameters of an instance method
        // take at most 255 slots.
        let ok = if methods {
            let this = usize::from(access & access::STATIC == 0);
            descriptor::method(text)
                .is_some_and(|d| d.param_slots() + this <= 255)
        } else {
            descriptor::field(text).is_some()
        };
        if !ok {
            let e = Reason::BadDescriptor(text.to_string());
            return Err(Error::new(desc_at, e));
        }
        let attributes = attribute::parse_all(r, pool, 0)?;
        v.push(Member {
            access,
            name,
            descriptor,
            attributes,
        });
    }
    Ok(v)
}

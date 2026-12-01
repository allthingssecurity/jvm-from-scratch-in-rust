//! The constant pool (JVMS 4.4): the numbers, strings and symbolic
//! references that the rest of the class file points into by index.
use crate::descriptor;
use crate::error::{Error, Reason, Result};
use crate::mutf8;
use crate::reader::Reader;

/// A CONSTANT_Utf8 string. Java strings are UTF-16 and may hold a
/// surrogate without its partner, which a Rust string cannot, so we keep
/// the exact UTF-16 units and, for names and lookups, a Rust string.
/// Chapter 20: the units only when the text cannot give them back (a
/// lone surrogate); a copy of every constant in UTF-16 was 25 MB for
/// Spring's 5,500 classes.
#[derive(Debug, Clone, PartialEq)]
pub struct Utf8 {
    units: Box<[u16]>,
    pub text: Box<str>,
}

impl Utf8 {
    pub fn new(units: Vec<u16>) -> Utf8 {
        let text = crate::mutf8::to_string_lossy(&units).into_boxed_str();
        let exact = text.encode_utf16().eq(units.iter().copied());
        let units = if exact {
            Box::default()
        } else {
            units.into_boxed_slice()
        };
        Utf8 { units, text }
    }

    /// The exact UTF-16 units, as javac wrote them.
    pub fn units(&self) -> std::borrow::Cow<'_, [u16]> {
        if self.units.is_empty() {
            self.text.encode_utf16().collect::<Vec<u16>>().into()
        } else {
            self.units[..].into()
        }
    }

    /// The bytes of the UTF-16 copy it keeps (chapter 20's census).
    pub fn held_units(&self) -> usize {
        self.units.len() * 2
    }
}

/// One constant pool entry. Indexes into the pool are u16, as in the file.
#[derive(Debug, Clone, PartialEq)]
pub enum Constant {
    /// Index 0, and the slot after a Long or Double (JVMS 4.4.5).
    Unusable,
    Utf8(Utf8),
    Integer(i32),
    Float(f32),
    Long(i64),
    Double(f64),
    Class {
        name: u16,
    },
    String {
        utf8: u16,
    },
    Fieldref {
        class: u16,
        name_and_type: u16,
    },
    Methodref {
        class: u16,
        name_and_type: u16,
    },
    InterfaceMethodref {
        class: u16,
        name_and_type: u16,
    },
    NameAndType {
        name: u16,
        descriptor: u16,
    },
    MethodHandle {
        kind: u8,
        reference: u16,
    },
    MethodType {
        descriptor: u16,
    },
    Dynamic {
        bootstrap: u16,
        name_and_type: u16,
    },
    InvokeDynamic {
        bootstrap: u16,
        name_and_type: u16,
    },
    Module {
        name: u16,
    },
    Package {
        name: u16,
    },
}

/// What a constant pool index must name, for checks and error messages.
#[derive(Clone, Copy)]
pub struct Want {
    pub name: &'static str,
    pub zero_ok: bool,
    pub accepts: fn(&Constant) -> bool,
}

impl Want {
    /// The same kind, or index 0 for "none".
    pub const fn or_zero(self) -> Want {
        Want {
            zero_ok: true,
            ..self
        }
    }
}

macro_rules! want {
    ($id:ident, $name:expr, $pat:pat) => {
        pub const $id: Want = Want {
            name: $name,
            zero_ok: false,
            accepts: |c| matches!(c, $pat),
        };
    };
}

want!(UTF8, "a Utf8", Constant::Utf8(_));
want!(INTEGER, "an Integer", Constant::Integer(_));
want!(FLOAT, "a Float", Constant::Float(_));
want!(LONG, "a Long", Constant::Long(_));
want!(DOUBLE, "a Double", Constant::Double(_));
want!(CLASS, "a Class", Constant::Class { .. });
want!(NAME_AND_TYPE, "a NameAndType", Constant::NameAndType { .. });
want!(
    METHOD_HANDLE,
    "a MethodHandle",
    Constant::MethodHandle { .. }
);
want!(MODULE, "a Module", Constant::Module { .. });
want!(PACKAGE, "a Package", Constant::Package { .. });
want!(FIELDREF, "a Fieldref", Constant::Fieldref { .. });
want!(METHODREF, "a Methodref", Constant::Methodref { .. });
want!(
    ANY_METHODREF,
    "a Methodref or InterfaceMethodref",
    Constant::Methodref { .. } | Constant::InterfaceMethodref { .. }
);
want!(
    INTERFACE_METHODREF,
    "an InterfaceMethodref",
    Constant::InterfaceMethodref { .. }
);
// JVMS 4.7.2: what a ConstantValue attribute may point to.
want!(
    CONSTANT_VALUE,
    "an Integer, Float, Long, Double or String",
    Constant::Integer(_)
        | Constant::Float(_)
        | Constant::Long(_)
        | Constant::Double(_)
        | Constant::String { .. }
);
// JVMS 4.4: loadable constants, the arguments of a bootstrap method.
want!(
    LOADABLE,
    "a loadable constant",
    Constant::Integer(_)
        | Constant::Float(_)
        | Constant::Long(_)
        | Constant::Double(_)
        | Constant::Class { .. }
        | Constant::String { .. }
        | Constant::MethodHandle { .. }
        | Constant::MethodType { .. }
        | Constant::Dynamic { .. }
);
want!(
    ANY,
    "a constant",
    Constant::Utf8(_)
        | Constant::Integer(_)
        | Constant::Float(_)
        | Constant::Long(_)
        | Constant::Double(_)
        | Constant::Class { .. }
        | Constant::String { .. }
        | Constant::Fieldref { .. }
        | Constant::Methodref { .. }
        | Constant::InterfaceMethodref { .. }
        | Constant::NameAndType { .. }
        | Constant::MethodHandle { .. }
        | Constant::MethodType { .. }
        | Constant::Dynamic { .. }
        | Constant::InvokeDynamic { .. }
        | Constant::Module { .. }
        | Constant::Package { .. }
);

/// The constant pool, indexed from 1 as in the file (JVMS 4.1:
/// "indexed from 1 to constant_pool_count - 1").
#[derive(Debug, Clone, Default)]
pub struct ConstantPool {
    entries: Vec<Constant>,
    /// File offset of each entry's tag byte, for error messages.
    offsets: Vec<usize>,
}

impl ConstantPool {
    pub fn parse(r: &mut Reader) -> Result<ConstantPool> {
        let count_at = r.offset();
        let count = r.u2()?;
        if count == 0 {
            let e = Reason::Invalid("constant_pool_count is 0");
            return Err(Error::new(count_at, e));
        }
        let mut pool = ConstantPool {
            entries: vec![Constant::Unusable],
            offsets: vec![count_at],
        };
        while pool.entries.len() < usize::from(count) {
            let at = r.offset();
            let c = parse_entry(r)?;
            let wide = matches!(c, Constant::Long(_) | Constant::Double(_));
            pool.entries.push(c);
            pool.offsets.push(at);
            if wide {
                // JVMS 4.4.5: the next index "must be valid but is
                // considered unusable", so it must exist.
                if pool.entries.len() == usize::from(count) {
                    let e = Reason::Invalid("Long or Double in last slot");
                    return Err(Error::new(at, e));
                }
                pool.entries.push(Constant::Unusable);
                pool.offsets.push(at);
            }
        }
        pool.check_references()?;
        Ok(pool)
    }

    /// The entry at index `i`, if it is a usable one.
    pub fn get(&self, i: u16) -> Option<&Constant> {
        match self.entries.get(usize::from(i)) {
            Some(Constant::Unusable) | None => None,
            c => c,
        }
    }

    /// The file offset of entry `i`'s tag byte.
    pub fn offset(&self, i: u16) -> usize {
        self.offsets.get(usize::from(i)).copied().unwrap_or(0)
    }

    /// constant_pool_count: one more than the highest index.
    pub fn count(&self) -> usize {
        self.entries.len()
    }

    /// Every usable entry with its index.
    pub fn iter(&self) -> impl Iterator<Item = (u16, &Constant)> {
        (0..=u16::MAX)
            .zip(&self.entries)
            .filter_map(|(i, c)| match c {
                Constant::Unusable => None,
                c => Some((i, c)),
            })
    }

    pub fn utf8_entry(&self, i: u16) -> Option<&Utf8> {
        match self.get(i)? {
            Constant::Utf8(u) => Some(u),
            _ => None,
        }
    }

    pub fn utf8(&self, i: u16) -> Option<&str> {
        self.utf8_entry(i).map(|u| &*u.text)
    }

    /// The name a Class entry points to, in internal form
    /// (`java/lang/Object`, JVMS 4.2.1).
    pub fn class_name(&self, i: u16) -> Option<&str> {
        match self.get(i)? {
            Constant::Class { name } => self.utf8(*name),
            _ => None,
        }
    }

    /// The name and descriptor of a NameAndType entry.
    pub fn name_and_type(&self, i: u16) -> Option<(&str, &str)> {
        match self.get(i)? {
            Constant::NameAndType { name, descriptor } => {
                Some((self.utf8(*name)?, self.utf8(*descriptor)?))
            }
            _ => None,
        }
    }

    /// Checks that index `i` names an entry `want` accepts; `at` is the
    /// file offset of the index, for the error.
    pub fn check(&self, i: u16, want: Want, at: usize) -> Result<()> {
        let ok = match self.get(i) {
            None => i == 0 && want.zero_ok,
            Some(c) => (want.accepts)(c),
        };
        if ok {
            Ok(())
        } else {
            let reason = Reason::BadIndex {
                index: i,
                want: want.name,
            };
            Err(Error::new(at, reason))
        }
    }

    /// JVMS 4.4: each entry's indexes must name entries of the right kind.
    /// Checked once the whole pool is read, since an entry may point
    /// forward. Bootstrap method indexes are checked by ClassFile::parse,
    /// once the BootstrapMethods attribute has been read.
    fn check_references(&self) -> Result<()> {
        for (i, c) in self.iter() {
            let at = self.offset(i);
            let checks: &[(u16, Want)] = match *c {
                Constant::Class { name } => &[(name, UTF8)],
                Constant::String { utf8 } => &[(utf8, UTF8)],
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
                } => &[(class, CLASS), (name_and_type, NAME_AND_TYPE)],
                Constant::NameAndType { name, descriptor } => {
                    &[(name, UTF8), (descriptor, UTF8)]
                }
                Constant::MethodHandle { kind, reference } => {
                    &[(reference, method_handle_target(kind, at)?)]
                }
                Constant::MethodType { descriptor } => &[(descriptor, UTF8)],
                Constant::Dynamic { name_and_type, .. }
                | Constant::InvokeDynamic { name_and_type, .. } => {
                    &[(name_and_type, NAME_AND_TYPE)]
                }
                Constant::Module { name } | Constant::Package { name } => {
                    &[(name, UTF8)]
                }
                _ => &[],
            };
            for &(index, want) in checks {
                self.check(index, want, at)?;
            }
            self.check_descriptor(c, at)?;
        }
        Ok(())
    }

    /// JVMS 4.4.2, 4.4.9, 4.4.10: the descriptor of a field or method
    /// reference, of a MethodType and of a Dynamic or InvokeDynamic must
    /// be well formed. The VM takes them apart without checking again
    /// (the verifier's split_method, the interpreter's argument count), so
    /// this crate checks them, as it checks the descriptors of the
    /// class's own fields and methods. Chapter 19's fuzzer found a
    /// Methodref whose descriptor was `(L)V`.
    fn check_descriptor(&self, c: &Constant, at: usize) -> Result<()> {
        let nat = |i: u16| self.name_and_type(i).map(|(_, d)| d);
        let (desc, method) = match *c {
            Constant::Fieldref { name_and_type, .. }
            | Constant::Dynamic { name_and_type, .. } => {
                (nat(name_and_type), false)
            }
            Constant::Methodref { name_and_type, .. }
            | Constant::InterfaceMethodref { name_and_type, .. }
            | Constant::InvokeDynamic { name_and_type, .. } => {
                (nat(name_and_type), true)
            }
            Constant::MethodType { descriptor } => {
                (self.utf8(descriptor), true)
            }
            _ => (None, false),
        };
        let Some(d) = desc else { return Ok(()) };
        let ok = if method {
            descriptor::method(d).is_some()
        } else {
            descriptor::field(d).is_some()
        };
        if ok {
            Ok(())
        } else {
            Err(Error::new(at, Reason::BadDescriptor(d.to_string())))
        }
    }
}

/// JVMS 4.4.8: what a MethodHandle of each reference kind points to.
/// Kinds 6 and 7 may name an interface method in class files of version
/// 52 and later; we accept that for every version.
fn method_handle_target(kind: u8, at: usize) -> Result<Want> {
    match kind {
        1..=4 => Ok(FIELDREF),
        5 | 8 => Ok(METHODREF),
        6 | 7 => Ok(ANY_METHODREF),
        9 => Ok(INTERFACE_METHODREF),
        _ => {
            let e = Reason::Invalid("MethodHandle reference_kind not 1 to 9");
            Err(Error::new(at, e))
        }
    }
}

/// One entry: a tag byte, then the layout Table 4.4-B gives that tag.
fn parse_entry(r: &mut Reader) -> Result<Constant> {
    let tag_at = r.offset();
    let tag = r.u1()?;
    let c = match tag {
        1 => {
            let len = usize::from(r.u2()?);
            let start = r.offset();
            let bytes = r.bytes(len)?;
            let units = mutf8::decode(bytes)
                .map_err(|i| Error::new(start + i, Reason::BadUtf8))?;
            Constant::Utf8(Utf8::new(units))
        }
        3 => Constant::Integer(r.u4()? as i32),
        4 => Constant::Float(f32::from_bits(r.u4()?)),
        5 => Constant::Long(r.u8()? as i64),
        6 => Constant::Double(f64::from_bits(r.u8()?)),
        7 => Constant::Class { name: r.u2()? },
        8 => Constant::String { utf8: r.u2()? },
        9 => Constant::Fieldref {
            class: r.u2()?,
            name_and_type: r.u2()?,
        },
        10 => Constant::Methodref {
            class: r.u2()?,
            name_and_type: r.u2()?,
        },
        11 => Constant::InterfaceMethodref {
            class: r.u2()?,
            name_and_type: r.u2()?,
        },
        12 => Constant::NameAndType {
            name: r.u2()?,
            descriptor: r.u2()?,
        },
        15 => Constant::MethodHandle {
            kind: r.u1()?,
            reference: r.u2()?,
        },
        16 => Constant::MethodType {
            descriptor: r.u2()?,
        },
        17 => Constant::Dynamic {
            bootstrap: r.u2()?,
            name_and_type: r.u2()?,
        },
        18 => Constant::InvokeDynamic {
            bootstrap: r.u2()?,
            name_and_type: r.u2()?,
        },
        19 => Constant::Module { name: r.u2()? },
        20 => Constant::Package { name: r.u2()? },
        _ => return Err(Error::new(tag_at, Reason::BadTag(tag))),
    };
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::Utf8;

    #[test]
    fn utf8_gives_back_its_exact_units() {
        // ASCII, a lone high surrogate, a pair (an emoji), nothing.
        let cases =
            [vec![0x48, 0x69], vec![0xd800, 0x41], vec![0xd83d, 0xde00]];
        for units in cases.into_iter().chain([Vec::new()]) {
            assert_eq!(&*Utf8::new(units.clone()).units(), &units[..]);
        }
        assert_eq!(Utf8::new(vec![0x41]).held_units(), 0);
        assert_eq!(Utf8::new(vec![0xd800]).held_units(), 2);
    }
}

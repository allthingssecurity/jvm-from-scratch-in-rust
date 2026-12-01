//! Annotations as class files store them (JVMS 4.7.16 to 4.7.22). The VM
//! itself ignores them; reflection reads them through natives.
use crate::constant::{self, ConstantPool, UTF8};
use crate::error::{Error, Reason, Result};
use crate::reader::Reader;

/// Annotations nest (an annotation inside an array inside an annotation);
/// a limit keeps a crafted file from overflowing the parser's stack.
const MAX_DEPTH: u32 = 64;

#[derive(Debug, Clone, PartialEq)]
pub struct Annotation {
    /// A Utf8 field descriptor: the annotation interface.
    pub type_index: u16,
    /// Element name (a Utf8) and value.
    pub pairs: Vec<(u16, ElementValue)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ElementValue {
    /// Tags B C D F I J S Z s: a constant pool entry.
    Const {
        tag: u8,
        index: u16,
    },
    Enum {
        type_name: u16,
        const_name: u16,
    },
    Class(u16),
    Annotation(Annotation),
    Array(Vec<ElementValue>),
}

/// JVMS 4.7.20: a type annotation says where in a type it applies.
#[derive(Debug, Clone, PartialEq)]
pub struct TypeAnnotation {
    pub target_type: u8,
    pub target: Target,
    /// (type_path_kind, type_argument_index) steps into the type.
    pub path: Vec<(u8, u8)>,
    pub annotation: Annotation,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    TypeParameter(u8),
    Supertype(u16),
    TypeParameterBound {
        param: u8,
        bound: u8,
    },
    Empty,
    FormalParameter(u8),
    Throws(u16),
    /// (start_pc, length, index) of each live range of the variable.
    LocalVar(Vec<(u16, u16, u16)>),
    Catch(u16),
    Offset(u16),
    TypeArgument {
        offset: u16,
        index: u8,
    },
}

pub fn annotations(
    r: &mut Reader,
    p: &ConstantPool,
) -> Result<Vec<Annotation>> {
    let n = r.u2()?;
    (0..n).map(|_| annotation(r, p, 0)).collect()
}

pub fn parameter_annotations(
    r: &mut Reader,
    p: &ConstantPool,
) -> Result<Vec<Vec<Annotation>>> {
    let n = r.u1()?;
    (0..n).map(|_| annotations(r, p)).collect()
}

pub fn type_annotations(
    r: &mut Reader,
    p: &ConstantPool,
) -> Result<Vec<TypeAnnotation>> {
    let n = r.u2()?;
    (0..n).map(|_| type_annotation(r, p)).collect()
}

pub fn annotation(
    r: &mut Reader,
    p: &ConstantPool,
    depth: u32,
) -> Result<Annotation> {
    if depth > MAX_DEPTH {
        return Err(r.error(Reason::Invalid("annotations nested too deep")));
    }
    let type_index = r.index(p, UTF8)?;
    let n = r.u2()?;
    let pairs = (0..n)
        .map(|_| Ok((r.index(p, UTF8)?, element_value(r, p, depth + 1)?)))
        .collect::<Result<_>>()?;
    Ok(Annotation { type_index, pairs })
}

pub fn element_value(
    r: &mut Reader,
    p: &ConstantPool,
    depth: u32,
) -> Result<ElementValue> {
    if depth > MAX_DEPTH {
        return Err(r.error(Reason::Invalid("annotations nested too deep")));
    }
    let at = r.offset();
    let tag = r.u1()?;
    Ok(match tag {
        // JVMS 4.7.16.1: which constant each tag points to.
        b'B' | b'C' | b'I' | b'S' | b'Z' => ElementValue::Const {
            tag,
            index: r.index(p, constant::INTEGER)?,
        },
        b'D' | b'F' | b'J' | b's' => {
            let want = match tag {
                b'D' => constant::DOUBLE,
                b'F' => constant::FLOAT,
                b'J' => constant::LONG,
                _ => UTF8,
            };
            ElementValue::Const {
                tag,
                index: r.index(p, want)?,
            }
        }
        b'e' => ElementValue::Enum {
            type_name: r.index(p, UTF8)?,
            const_name: r.index(p, UTF8)?,
        },
        b'c' => ElementValue::Class(r.index(p, UTF8)?),
        b'@' => ElementValue::Annotation(annotation(r, p, depth + 1)?),
        b'[' => {
            let n = r.u2()?;
            let v = (0..n).map(|_| element_value(r, p, depth + 1));
            ElementValue::Array(v.collect::<Result<_>>()?)
        }
        _ => {
            let why = Reason::Invalid("bad element_value tag");
            return Err(Error::new(at, why));
        }
    })
}

fn type_annotation(r: &mut Reader, p: &ConstantPool) -> Result<TypeAnnotation> {
    let at = r.offset();
    let target_type = r.u1()?;
    let target = match target_type {
        0x00 | 0x01 => Target::TypeParameter(r.u1()?),
        0x10 => Target::Supertype(r.u2()?),
        0x11 | 0x12 => Target::TypeParameterBound {
            param: r.u1()?,
            bound: r.u1()?,
        },
        0x13..=0x15 => Target::Empty,
        0x16 => Target::FormalParameter(r.u1()?),
        0x17 => Target::Throws(r.u2()?),
        0x40 | 0x41 => {
            let n = r.u2()?;
            let v = (0..n).map(|_| Ok((r.u2()?, r.u2()?, r.u2()?)));
            Target::LocalVar(v.collect::<Result<_>>()?)
        }
        0x42 => Target::Catch(r.u2()?),
        0x43..=0x46 => Target::Offset(r.u2()?),
        0x47..=0x4b => Target::TypeArgument {
            offset: r.u2()?,
            index: r.u1()?,
        },
        _ => {
            let why = Reason::Invalid("bad type annotation target_type");
            return Err(Error::new(at, why));
        }
    };
    let n = r.u1()?;
    let path = (0..n)
        .map(|_| Ok((r.u1()?, r.u1()?)))
        .collect::<Result<_>>()?;
    let annotation = annotation(r, p, 0)?;
    Ok(TypeAnnotation {
        target_type,
        target,
        path,
        annotation,
    })
}

/// The bytes of a RuntimeVisibleAnnotations attribute (without its
/// six-byte header) for `v`: what reflection hands to the JDK's
/// AnnotationParser, which reads them again with the constant pool. The
/// format is canonical, so this gives back the bytes the parser read.
pub fn write_annotations(v: &[Annotation]) -> Vec<u8> {
    let mut out = Vec::new();
    put_u2(&mut out, v.len());
    for a in v {
        write_annotation(&mut out, a);
    }
    out
}

/// RuntimeVisibleParameterAnnotations' bytes: a count of parameters,
/// then each parameter's annotations.
pub fn write_parameter_annotations(v: &[Vec<Annotation>]) -> Vec<u8> {
    let mut out = vec![v.len() as u8];
    for p in v {
        put_u2(&mut out, p.len());
        for a in p {
            write_annotation(&mut out, a);
        }
    }
    out
}

/// AnnotationDefault's bytes: one element value.
pub fn write_element_value(v: &ElementValue) -> Vec<u8> {
    let mut out = Vec::new();
    write_value(&mut out, v);
    out
}

fn put_u2(out: &mut Vec<u8>, n: usize) {
    out.extend_from_slice(&(n as u16).to_be_bytes());
}

fn write_annotation(out: &mut Vec<u8>, a: &Annotation) {
    put_u2(out, usize::from(a.type_index));
    put_u2(out, a.pairs.len());
    for (name, v) in &a.pairs {
        put_u2(out, usize::from(*name));
        write_value(out, v);
    }
}

fn write_value(out: &mut Vec<u8>, v: &ElementValue) {
    match v {
        ElementValue::Const { tag, index } => {
            out.push(*tag);
            put_u2(out, usize::from(*index));
        }
        ElementValue::Enum {
            type_name,
            const_name,
        } => {
            out.push(b'e');
            put_u2(out, usize::from(*type_name));
            put_u2(out, usize::from(*const_name));
        }
        ElementValue::Class(i) => {
            out.push(b'c');
            put_u2(out, usize::from(*i));
        }
        ElementValue::Annotation(a) => {
            out.push(b'@');
            write_annotation(out, a);
        }
        ElementValue::Array(v) => {
            out.push(b'[');
            put_u2(out, v.len());
            for x in v {
                write_value(out, x);
            }
        }
    }
}

//! Attributes (JVMS 4.7): named, length-prefixed records attached to the
//! class, its fields, its methods and their code. We parse the ones the
//! JVMS defines and keep any other as bytes, as the JVMS asks ("silently
//! ignore any or all attributes that it does not recognize").
use crate::annotation::{self, Annotation, ElementValue, TypeAnnotation};
use crate::constant::{self as cp, ConstantPool};
use crate::error::{Error, Reason, Result};
use crate::reader::Reader;
use crate::stackmap::{self, Frame};

/// Attributes nest only through Code and Record; a crafted file could nest
/// Code inside Code inside Code until the parser's stack overflows.
const MAX_DEPTH: u32 = 4;

#[derive(Debug, Clone, PartialEq)]
pub enum Attribute {
    ConstantValue(u16),
    Code(Code),
    StackMapTable(Vec<Frame>),
    /// Class constants: the checked exceptions a method declares.
    Exceptions(Vec<u16>),
    InnerClasses(Vec<InnerClass>),
    EnclosingMethod {
        class: u16,
        method: u16,
    },
    Synthetic,
    Signature(u16),
    SourceFile(u16),
    SourceDebugExtension(Vec<u8>),
    LineNumberTable(Vec<LineNumber>),
    LocalVariableTable(Vec<LocalVariable>),
    LocalVariableTypeTable(Vec<LocalVariable>),
    Deprecated,
    RuntimeVisibleAnnotations(Vec<Annotation>),
    RuntimeInvisibleAnnotations(Vec<Annotation>),
    RuntimeVisibleParameterAnnotations(Vec<Vec<Annotation>>),
    RuntimeInvisibleParameterAnnotations(Vec<Vec<Annotation>>),
    RuntimeVisibleTypeAnnotations(Vec<TypeAnnotation>),
    RuntimeInvisibleTypeAnnotations(Vec<TypeAnnotation>),
    AnnotationDefault(ElementValue),
    BootstrapMethods(Vec<BootstrapMethod>),
    MethodParameters(Vec<MethodParameter>),
    NestHost(u16),
    NestMembers(Vec<u16>),
    Record(Vec<RecordComponent>),
    PermittedSubclasses(Vec<u16>),
    /// Any other attribute, Module and its companions included: the name
    /// (a Utf8 index) and the bytes.
    Other {
        name: u16,
        bytes: Vec<u8>,
    },
}

/// JVMS 4.7.3: a method's bytecode and what goes with it.
#[derive(Debug, Clone, PartialEq)]
pub struct Code {
    pub max_stack: u16,
    pub max_locals: u16,
    pub code: Vec<u8>,
    pub handlers: Vec<Handler>,
    pub attributes: Vec<Attribute>,
}

/// One exception_table entry: instructions in start_pc..end_pc that throw
/// catch_type (a Class, or 0 for any) continue at handler_pc.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Handler {
    pub start_pc: u16,
    pub end_pc: u16,
    pub handler_pc: u16,
    pub catch_type: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InnerClass {
    pub inner: u16,
    pub outer: u16,
    pub name: u16,
    pub access: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineNumber {
    pub start_pc: u16,
    pub line: u16,
}

/// An entry of LocalVariableTable (`descriptor` is a field descriptor)
/// or LocalVariableTypeTable (it is a generic signature).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalVariable {
    pub start_pc: u16,
    pub length: u16,
    pub name: u16,
    pub descriptor: u16,
    pub slot: u16,
}

/// JVMS 4.7.23: the bootstrap method an invokedynamic or a Dynamic
/// constant names, and its static arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootstrapMethod {
    pub method: u16,
    pub args: Vec<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MethodParameter {
    pub name: u16,
    pub access: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecordComponent {
    pub name: u16,
    pub descriptor: u16,
    pub attributes: Vec<Attribute>,
}

/// Reads `attributes_count` and the attributes after it.
pub fn parse_all(
    r: &mut Reader,
    pool: &ConstantPool,
    depth: u32,
) -> Result<Vec<Attribute>> {
    if depth > MAX_DEPTH {
        return Err(r.error(Reason::Invalid("attributes nested too deep")));
    }
    let n = r.u2()?;
    let mut v = Vec::with_capacity(usize::from(n));
    for _ in 0..n {
        let name = r.index(pool, cp::UTF8)?;
        let len = r.u4()?;
        // The body gets its own reader: no attribute can read past the
        // length it declares, and it must use all of it.
        let mut body = r.sub(len as usize)?;
        let text = pool.utf8(name).unwrap_or("");
        v.push(parse_one(text, name, &mut body, pool, depth)?);
        body.finish()?;
    }
    Ok(v)
}

fn parse_one(
    text: &str,
    name: u16,
    r: &mut Reader,
    pool: &ConstantPool,
    depth: u32,
) -> Result<Attribute> {
    use Attribute as A;
    Ok(match text {
        "ConstantValue" => A::ConstantValue(r.index(pool, cp::CONSTANT_VALUE)?),
        "Code" => A::Code(code(r, pool, depth)?),
        "StackMapTable" => A::StackMapTable(stackmap::parse(r, pool)?),
        "Exceptions" => A::Exceptions(r.indexes(pool, cp::CLASS)?),
        "InnerClasses" => A::InnerClasses(inner_classes(r, pool)?),
        "EnclosingMethod" => A::EnclosingMethod {
            class: r.index(pool, cp::CLASS)?,
            method: r.index(pool, cp::NAME_AND_TYPE.or_zero())?,
        },
        "Synthetic" => A::Synthetic,
        "Signature" => A::Signature(r.index(pool, cp::UTF8)?),
        "SourceFile" => A::SourceFile(r.index(pool, cp::UTF8)?),
        "SourceDebugExtension" => {
            A::SourceDebugExtension(r.bytes(r.left())?.to_vec())
        }
        "LineNumberTable" => A::LineNumberTable(line_numbers(r)?),
        "LocalVariableTable" => A::LocalVariableTable(locals(r, pool)?),
        "LocalVariableTypeTable" => A::LocalVariableTypeTable(locals(r, pool)?),
        "Deprecated" => A::Deprecated,
        "RuntimeVisibleAnnotations" => {
            A::RuntimeVisibleAnnotations(annotation::annotations(r, pool)?)
        }
        "RuntimeInvisibleAnnotations" => {
            A::RuntimeInvisibleAnnotations(annotation::annotations(r, pool)?)
        }
        "RuntimeVisibleParameterAnnotations" => {
            let a = annotation::parameter_annotations(r, pool)?;
            A::RuntimeVisibleParameterAnnotations(a)
        }
        "RuntimeInvisibleParameterAnnotations" => {
            let a = annotation::parameter_annotations(r, pool)?;
            A::RuntimeInvisibleParameterAnnotations(a)
        }
        "RuntimeVisibleTypeAnnotations" => {
            let a = annotation::type_annotations(r, pool)?;
            A::RuntimeVisibleTypeAnnotations(a)
        }
        "RuntimeInvisibleTypeAnnotations" => {
            let a = annotation::type_annotations(r, pool)?;
            A::RuntimeInvisibleTypeAnnotations(a)
        }
        "AnnotationDefault" => {
            A::AnnotationDefault(annotation::element_value(r, pool, 0)?)
        }
        "BootstrapMethods" => A::BootstrapMethods(bootstrap_methods(r, pool)?),
        "MethodParameters" => A::MethodParameters(method_parameters(r, pool)?),
        "NestHost" => A::NestHost(r.index(pool, cp::CLASS)?),
        "NestMembers" => A::NestMembers(r.indexes(pool, cp::CLASS)?),
        "Record" => A::Record(record(r, pool, depth)?),
        "PermittedSubclasses" => {
            A::PermittedSubclasses(r.indexes(pool, cp::CLASS)?)
        }
        _ => A::Other {
            name,
            bytes: r.bytes(r.left())?.to_vec(),
        },
    })
}

/// JVMS 4.7.3. The checks on code_length and on the exception table are
/// the format checks; whether each pc starts an instruction is the
/// verifier's question (chapter 9).
fn code(r: &mut Reader, pool: &ConstantPool, depth: u32) -> Result<Code> {
    let max_stack = r.u2()?;
    let max_locals = r.u2()?;
    let len_at = r.offset();
    let len = r.u4()?;
    if len == 0 || len >= 65536 {
        let e = Reason::Invalid("code_length not in 1..65535");
        return Err(Error::new(len_at, e));
    }
    let code = r.bytes(len as usize)?.to_vec();
    let n = r.u2()?;
    let mut handlers = Vec::with_capacity(usize::from(n));
    for _ in 0..n {
        let at = r.offset();
        let h = Handler {
            start_pc: r.u2()?,
            end_pc: r.u2()?,
            handler_pc: r.u2()?,
            catch_type: r.index(pool, cp::CLASS.or_zero())?,
        };
        let in_code = |pc: u16| u32::from(pc) < len;
        let ok = h.start_pc < h.end_pc
            && u32::from(h.end_pc) <= len
            && in_code(h.handler_pc);
        if !ok {
            let e = Reason::Invalid("exception handler pc out of range");
            return Err(Error::new(at, e));
        }
        handlers.push(h);
    }
    let attributes = parse_all(r, pool, depth + 1)?;
    Ok(Code {
        max_stack,
        max_locals,
        code,
        handlers,
        attributes,
    })
}

fn inner_classes(
    r: &mut Reader,
    pool: &ConstantPool,
) -> Result<Vec<InnerClass>> {
    let n = r.u2()?;
    (0..n)
        .map(|_| {
            Ok(InnerClass {
                inner: r.index(pool, cp::CLASS)?,
                outer: r.index(pool, cp::CLASS.or_zero())?,
                name: r.index(pool, cp::UTF8.or_zero())?,
                access: r.u2()?,
            })
        })
        .collect()
}

fn line_numbers(r: &mut Reader) -> Result<Vec<LineNumber>> {
    let n = r.u2()?;
    (0..n)
        .map(|_| {
            Ok(LineNumber {
                start_pc: r.u2()?,
                line: r.u2()?,
            })
        })
        .collect()
}

fn locals(r: &mut Reader, pool: &ConstantPool) -> Result<Vec<LocalVariable>> {
    let n = r.u2()?;
    (0..n)
        .map(|_| {
            Ok(LocalVariable {
                start_pc: r.u2()?,
                length: r.u2()?,
                name: r.index(pool, cp::UTF8)?,
                descriptor: r.index(pool, cp::UTF8)?,
                slot: r.u2()?,
            })
        })
        .collect()
}

fn bootstrap_methods(
    r: &mut Reader,
    pool: &ConstantPool,
) -> Result<Vec<BootstrapMethod>> {
    let n = r.u2()?;
    (0..n)
        .map(|_| {
            Ok(BootstrapMethod {
                method: r.index(pool, cp::METHOD_HANDLE)?,
                args: r.indexes(pool, cp::LOADABLE)?,
            })
        })
        .collect()
}

fn method_parameters(
    r: &mut Reader,
    pool: &ConstantPool,
) -> Result<Vec<MethodParameter>> {
    let n = r.u1()?;
    (0..n)
        .map(|_| {
            Ok(MethodParameter {
                name: r.index(pool, cp::UTF8.or_zero())?,
                access: r.u2()?,
            })
        })
        .collect()
}

fn record(
    r: &mut Reader,
    pool: &ConstantPool,
    depth: u32,
) -> Result<Vec<RecordComponent>> {
    let n = r.u2()?;
    (0..n)
        .map(|_| {
            Ok(RecordComponent {
                name: r.index(pool, cp::UTF8)?,
                descriptor: r.index(pool, cp::UTF8)?,
                attributes: parse_all(r, pool, depth + 1)?,
            })
        })
        .collect()
}

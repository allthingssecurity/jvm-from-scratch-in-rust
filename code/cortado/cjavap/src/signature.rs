//! Generic signatures (JVMS 4.7.9.1), parsed and printed the way javap
//! does (com.sun.tools.classfile.Signature and Type in the JDK). Only
//! cjavap needs them: the VM runs on erased descriptors.
use std::fmt;

pub enum Type {
    Simple(String),
    Array(Box<Type>),
    Class {
        outer: Option<Box<Type>>,
        name: String,
        args: Vec<Type>,
    },
    Wildcard(char, Option<Box<Type>>),
    Method {
        type_params: Vec<Type>,
        params: Vec<Type>,
        ret: Box<Type>,
        throws: Vec<Type>,
    },
    /// A class signature: type parameters, superclass, interfaces.
    ClassSig {
        type_params: Vec<Type>,
        superclass: Box<Type>,
        interfaces: Vec<Type>,
    },
    Param {
        name: String,
        class_bound: Option<Box<Type>>,
        interface_bounds: Vec<Type>,
    },
}

/// Parses a signature; `None` if it breaks the grammar.
pub fn parse(sig: &str) -> Option<Type> {
    let mut p = P {
        s: sig.as_bytes(),
        i: 0,
    };
    let type_params = if p.peek()? == b'<' {
        p.type_params()?
    } else {
        Vec::new()
    };
    if p.peek()? == b'(' {
        p.i += 1;
        let mut params = Vec::new();
        while p.peek()? != b')' {
            params.push(p.ty()?);
        }
        p.i += 1;
        let ret = Box::new(p.ty()?);
        let mut throws = Vec::new();
        while p.peek() == Some(b'^') {
            p.i += 1;
            throws.push(p.ty()?);
        }
        return Some(Type::Method {
            type_params,
            params,
            ret,
            throws,
        });
    }
    let t = p.ty()?;
    if type_params.is_empty() && p.i == p.s.len() {
        return Some(t);
    }
    let mut interfaces = Vec::new();
    while p.i < p.s.len() {
        interfaces.push(p.ty()?);
    }
    Some(Type::ClassSig {
        type_params,
        superclass: Box::new(t),
        interfaces,
    })
}

struct P<'a> {
    s: &'a [u8],
    i: usize,
}

impl P<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn until(&mut self, end: u8) -> Option<String> {
        let rest = self.s.get(self.i..)?;
        let n = rest.iter().position(|&b| b == end)?;
        let name = String::from_utf8_lossy(rest.get(..n)?).into_owned();
        self.i += n + 1;
        Some(name)
    }

    fn ty(&mut self) -> Option<Type> {
        let c = self.peek()?;
        self.i += 1;
        let simple = |s: &str| Some(Type::Simple(s.to_string()));
        match c {
            b'B' => simple("byte"),
            b'C' => simple("char"),
            b'D' => simple("double"),
            b'F' => simple("float"),
            b'I' => simple("int"),
            b'J' => simple("long"),
            b'S' => simple("short"),
            b'V' => simple("void"),
            b'Z' => simple("boolean"),
            b'T' => Some(Type::Simple(self.until(b';')?)),
            b'[' => Some(Type::Array(Box::new(self.ty()?))),
            b'*' => Some(Type::Wildcard('*', None)),
            b'+' | b'-' => {
                Some(Type::Wildcard(c as char, Some(Box::new(self.ty()?))))
            }
            b'L' => self.class_type(),
            _ => None,
        }
    }

    /// `L` pkg/Name `<`args`>` (`.` Inner `<`args`>`)* `;`
    fn class_type(&mut self) -> Option<Type> {
        let mut outer: Option<Box<Type>> = None;
        let mut name = String::new();
        let mut args = Vec::new();
        loop {
            let c = self.peek()?;
            match c {
                b'<' => {
                    self.i += 1;
                    while self.peek()? != b'>' {
                        args.push(self.ty()?);
                    }
                    self.i += 1;
                }
                b'.' | b';' => {
                    self.i += 1;
                    let t = Type::Class {
                        outer: outer.take(),
                        name: std::mem::take(&mut name),
                        args: std::mem::take(&mut args),
                    };
                    if c == b';' {
                        return Some(t);
                    }
                    outer = Some(Box::new(t));
                }
                _ => {
                    // Names are UTF-8 here; take the whole character.
                    let rest =
                        std::str::from_utf8(self.s.get(self.i..)?).ok()?;
                    let ch = rest.chars().next()?;
                    name.push(ch);
                    self.i += ch.len_utf8();
                }
            }
        }
    }

    fn type_params(&mut self) -> Option<Vec<Type>> {
        self.i += 1;
        let mut v = Vec::new();
        while self.peek()? != b'>' {
            let name = self.until(b':')?;
            let class_bound = if self.peek()? != b':' {
                Some(Box::new(self.ty()?))
            } else {
                None
            };
            let mut interface_bounds = Vec::new();
            while self.peek()? == b':' {
                self.i += 1;
                interface_bounds.push(self.ty()?);
            }
            v.push(Type::Param {
                name,
                class_bound,
                interface_bounds,
            });
        }
        self.i += 1;
        Some(v)
    }
}

fn list(
    f: &mut fmt::Formatter<'_>,
    pre: &str,
    v: &[Type],
    post: &str,
) -> fmt::Result {
    if v.is_empty() {
        return Ok(());
    }
    f.write_str(pre)?;
    for (i, t) in v.iter().enumerate() {
        if i > 0 {
            f.write_str(", ")?;
        }
        write!(f, "{t}")?;
    }
    f.write_str(post)
}

/// Type.toString in the JDK: names keep their slashes; callers replace
/// them with dots where javap does.
impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Simple(n) => f.write_str(n),
            Type::Array(t) => write!(f, "{t}[]"),
            Type::Class { outer, name, args } => {
                if let Some(o) = outer {
                    write!(f, "{o}.")?;
                }
                f.write_str(name)?;
                list(f, "<", args, ">")
            }
            Type::Wildcard('*', _) => f.write_str("?"),
            Type::Wildcard(c, Some(b)) => {
                let kw = if *c == '+' { "extends" } else { "super" };
                write!(f, "? {kw} {b}")
            }
            Type::Wildcard(..) => f.write_str("?"),
            Type::Method {
                type_params,
                params,
                ret,
                throws,
            } => {
                list(f, "<", type_params, "> ")?;
                write!(f, "{ret} (")?;
                for (i, t) in params.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{t}")?;
                }
                f.write_str(")")?;
                list(f, " throws ", throws, "")
            }
            Type::ClassSig {
                type_params,
                superclass,
                interfaces,
            } => {
                list(f, "<", type_params, ">")?;
                write!(f, " extends {superclass}")?;
                list(f, " implements ", interfaces, "")
            }
            Type::Param {
                name,
                class_bound,
                interface_bounds,
            } => {
                f.write_str(name)?;
                let mut sep = " extends ";
                if let Some(b) = class_bound {
                    write!(f, "{sep}{b}")?;
                    sep = " & ";
                }
                for b in interface_bounds {
                    write!(f, "{sep}{b}")?;
                    sep = " & ";
                }
                Ok(())
            }
        }
    }
}

/// javap -v's class declaration tail for a class signature
/// (ClassWriter.JavaTypePrinter.visitClassSigType, verbose).
pub fn class_sig(t: &Type, is_interface: bool) -> String {
    let dots = |s: String| s.replace('/', ".");
    match t {
        Type::ClassSig {
            type_params,
            superclass,
            interfaces,
        } => {
            let mut s = String::new();
            let join = |v: &[Type]| {
                v.iter()
                    .map(|t| dots(t.to_string()))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            if !type_params.is_empty() {
                s += &format!("<{}>", join(type_params));
            }
            if is_interface {
                if !interfaces.is_empty() {
                    s += &format!(" extends {}", join(interfaces));
                }
            } else {
                s += &format!(" extends {}", dots(superclass.to_string()));
                if !interfaces.is_empty() {
                    s += &format!(" implements {}", join(interfaces));
                }
            }
            s
        }
        t => format!(" extends {}", dots(t.to_string())),
    }
}

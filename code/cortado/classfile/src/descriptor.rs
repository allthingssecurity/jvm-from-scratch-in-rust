//! Field and method descriptors (JVMS 4.3): the types of fields,
//! parameters and return values, written as strings like `[I` or
//! `(ILjava/lang/String;)V`.
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldType {
    Byte,
    Char,
    Double,
    Float,
    Int,
    Long,
    Short,
    Boolean,
    /// A class or interface, by its internal name (`java/lang/String`).
    Object(String),
    Array(Box<FieldType>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MethodDescriptor {
    pub params: Vec<FieldType>,
    /// `None` for `V`, a method that returns nothing.
    pub ret: Option<FieldType>,
}

impl FieldType {
    /// Local variable slots a value of this type takes (JVMS 2.6.1).
    pub fn slots(&self) -> usize {
        match self {
            FieldType::Long | FieldType::Double => 2,
            _ => 1,
        }
    }
}

impl MethodDescriptor {
    /// Slots the parameters take; with `this`, at most 255 (JVMS 4.3.3).
    pub fn param_slots(&self) -> usize {
        self.params.iter().map(FieldType::slots).sum()
    }
}

/// Parses a field descriptor, which must be the whole string.
pub fn field(s: &str) -> Option<FieldType> {
    let mut p = Parser {
        s: s.as_bytes(),
        i: 0,
    };
    let t = p.field_type()?;
    p.at_end().then_some(t)
}

/// Parses a method descriptor: `(` parameters `)` return type.
pub fn method(s: &str) -> Option<MethodDescriptor> {
    let mut p = Parser {
        s: s.as_bytes(),
        i: 0,
    };
    p.eat(b'(')?;
    let mut params = Vec::new();
    while p.peek()? != b')' {
        params.push(p.field_type()?);
    }
    p.eat(b')')?;
    let ret = if p.peek()? == b'V' {
        p.i += 1;
        None
    } else {
        Some(p.field_type()?)
    };
    let d = MethodDescriptor { params, ret };
    (p.at_end() && d.param_slots() <= 255).then_some(d)
}

/// A method descriptor's parameters and return type as text:
/// `(ILjava/lang/String;)V` gives `ILjava/lang/String;` and `V`. Found by
/// parsing, not by looking for the first `)`: a class name may contain
/// one (JVMS 4.2.2 forbids only `.`, `;`, `[` and `/`), and chapter 19's
/// fuzzer made `Ljava)lang/String;`, which the verifier then split in
/// the wrong place.
pub fn split(s: &str) -> Option<(&str, &str)> {
    let mut p = Parser {
        s: s.as_bytes(),
        i: 0,
    };
    p.eat(b'(')?;
    while p.peek()? != b')' {
        p.field_type()?;
    }
    Some((s.get(1..p.i)?, s.get(p.i + 1..)?))
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn eat(&mut self, b: u8) -> Option<()> {
        (self.peek()? == b).then(|| self.i += 1)
    }

    fn at_end(&self) -> bool {
        self.i == self.s.len()
    }

    fn field_type(&mut self) -> Option<FieldType> {
        let mut dims = 0;
        while self.peek()? == b'[' {
            self.i += 1;
            dims += 1;
        }
        // JVMS 4.3.2: an array type has at most 255 dimensions.
        if dims > 255 {
            return None;
        }
        let c = self.peek()?;
        self.i += 1;
        let mut t = match c {
            b'B' => FieldType::Byte,
            b'C' => FieldType::Char,
            b'D' => FieldType::Double,
            b'F' => FieldType::Float,
            b'I' => FieldType::Int,
            b'J' => FieldType::Long,
            b'S' => FieldType::Short,
            b'Z' => FieldType::Boolean,
            b'L' => {
                let rest = self.s.get(self.i..)?;
                let len = rest.iter().position(|&b| b == b';')?;
                let name = std::str::from_utf8(rest.get(..len)?).ok()?;
                if !valid_class_name(name) {
                    return None;
                }
                self.i += len + 1;
                FieldType::Object(name.to_string())
            }
            _ => return None,
        };
        for _ in 0..dims {
            t = FieldType::Array(Box::new(t));
        }
        Some(t)
    }
}

/// JVMS 4.2.1 and 4.2.2: an internal class name is one or more unqualified
/// names separated by `/`; none is empty or contains `.`, `;` or `[`.
fn valid_class_name(name: &str) -> bool {
    name.split('/')
        .all(|part| !part.is_empty() && !part.contains(['.', ';', '[']))
}

/// The Java source form javap prints: `int`, `java.lang.String[]`.
impl fmt::Display for FieldType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FieldType::Byte => f.write_str("byte"),
            FieldType::Char => f.write_str("char"),
            FieldType::Double => f.write_str("double"),
            FieldType::Float => f.write_str("float"),
            FieldType::Int => f.write_str("int"),
            FieldType::Long => f.write_str("long"),
            FieldType::Short => f.write_str("short"),
            FieldType::Boolean => f.write_str("boolean"),
            FieldType::Object(name) => f.write_str(&name.replace('/', ".")),
            FieldType::Array(t) => write!(f, "{t}[]"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields() {
        assert_eq!(field("I"), Some(FieldType::Int));
        let s = FieldType::Object("java/lang/String".into());
        assert_eq!(
            field("[[Ljava/lang/String;").unwrap().to_string(),
            "java.lang.String[][]"
        );
        assert_eq!(field("Ljava/lang/String;"), Some(s));
        for bad in [
            "",
            "V",
            "L;",
            "Ljava/lang/String",
            "II",
            "La//b;",
            "[",
            "Ljava.lang.String;",
        ] {
            assert_eq!(field(bad), None, "{bad}");
        }
        assert!(field(&format!("{}I", "[".repeat(255))).is_some());
        assert!(field(&format!("{}I", "[".repeat(256))).is_none());
    }

    #[test]
    fn methods() {
        let m = method("(IJ[Ljava/lang/Object;)V").unwrap();
        assert_eq!(m.params.len(), 3);
        assert_eq!(m.param_slots(), 4);
        assert_eq!(m.ret, None);
        assert_eq!(method("()Z").unwrap().ret, Some(FieldType::Boolean));
        for bad in ["", "()", "(V)V", "(I", "()VV", "I", "(I)"] {
            assert_eq!(method(bad), None, "{bad}");
        }
        // 128 longs take 256 slots: one too many.
        assert!(method(&format!("({})V", "J".repeat(127))).is_some());
        assert!(method(&format!("({})V", "J".repeat(128))).is_none());
    }
}

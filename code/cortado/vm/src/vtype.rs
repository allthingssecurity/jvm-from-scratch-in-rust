//! The verifier's types and frames (JVMS 4.10.1.2, 4.10.1.4): what a
//! local variable or an operand stack slot holds at an instruction, as far
//! as the bytecode can tell, and the errors that come out of checking
//! them, printed the way HotSpot prints them (verifier.cpp's
//! ErrorContext).
use std::fmt::{self, Write};
use std::sync::Arc;

/// A verification type. A long or double takes two slots, the second
/// holding Long2 or Double2, as HotSpot's verifier keeps them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VType {
    /// Unusable: nothing, or half of something.
    Top,
    Int,
    Float,
    Long,
    Double,
    Long2,
    Double2,
    Null,
    /// `this` in a constructor before it calls super() or this().
    UninitThis,
    /// What `new` at this offset made, before its constructor ran.
    Uninit(u16),
    /// A class, interface or array, by its internal name (`java/lang/
    /// String`) or array descriptor (`[I`, `[Ljava/lang/String;`).
    Ref(Arc<str>),
}

impl VType {
    /// The type a field descriptor names, as the verifier sees it: the
    /// small integral types are int (JVMS 4.10.1.2).
    pub fn of(desc: &str) -> VType {
        match desc.as_bytes().first() {
            Some(b'J') => VType::Long,
            Some(b'D') => VType::Double,
            Some(b'F') => VType::Float,
            Some(b'L') => VType::Ref(desc[1..desc.len() - 1].into()),
            Some(b'[') => VType::Ref(desc.into()),
            _ => VType::Int,
        }
    }

    /// The type of a Class constant: a name or an array descriptor.
    pub fn class(name: &str) -> VType {
        VType::Ref(name.into())
    }

    pub fn is_cat2(&self) -> bool {
        matches!(self, VType::Long | VType::Double)
    }

    /// The second slot of a long or double.
    pub fn is_cat2_2nd(&self) -> bool {
        matches!(self, VType::Long2 | VType::Double2)
    }

    /// A value that takes one slot.
    pub fn is_cat1(&self) -> bool {
        !matches!(
            self,
            VType::Top
                | VType::Long
                | VType::Double
                | VType::Long2
                | VType::Double2
        )
    }

    pub fn is_reference(&self) -> bool {
        matches!(
            self,
            VType::Null | VType::UninitThis | VType::Uninit(_) | VType::Ref(_)
        )
    }

    /// An array type's name, if this is one.
    pub fn array(&self) -> Option<&str> {
        match self {
            VType::Ref(n) if n.starts_with('[') => Some(n),
            _ => None,
        }
    }

    /// The element type of an array type.
    pub fn component(&self) -> Option<VType> {
        self.array().map(|a| VType::of(&a[1..]))
    }
}

/// HotSpot's names (VerificationType::print_on).
impl fmt::Display for VType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VType::Top => f.write_str("top"),
            VType::Int => f.write_str("integer"),
            VType::Float => f.write_str("float"),
            VType::Long => f.write_str("long"),
            VType::Double => f.write_str("double"),
            VType::Long2 => f.write_str("long_2nd"),
            VType::Double2 => f.write_str("double_2nd"),
            VType::Null => f.write_str("null"),
            VType::UninitThis => f.write_str("uninitializedThis"),
            VType::Uninit(pc) => write!(f, "uninitialized {pc}"),
            VType::Ref(n) => write!(f, "'{n}'"),
        }
    }
}

/// The types at one instruction (JVMS 4.10.1.4): the locals, the operand
/// stack, and whether `this` is still uninitialized. As in HotSpot, the
/// stack is an array of max_stack slots and a height, so that popping
/// leaves the values in place and an error report can show the stack as
/// it was when the instruction started (StackMapFrame's mark).
#[derive(Debug, Clone)]
pub(crate) struct Frame {
    pub offset: usize,
    pub locals: Vec<VType>,
    /// Locals in use: those up to the highest one set, for printing.
    pub locals_size: usize,
    pub stack: Vec<VType>,
    pub sp: usize,
    pub this_uninit: bool,
    /// The stack height when the current instruction started.
    pub mark: usize,
}

/// Where a type in an error message came from (HotSpot's TypeOrigin).
#[derive(Debug, Clone)]
pub(crate) enum Origin {
    Local(usize),
    Stack(usize),
    MapLocal(usize),
    MapStack(usize),
    Pool(u16),
    Sig,
    Implicit,
}

/// Why a method failed (HotSpot's ErrorContext): the message, the
/// instruction, and the details HotSpot prints after it.
#[derive(Debug, Clone)]
pub(crate) struct Fail {
    pub message: String,
    pub bci: Option<usize>,
    pub reason: Reason,
    /// The current frame and the stack map frame, if they matter.
    pub frame: Option<Frame>,
    pub map: Option<Frame>,
    /// A ClassFormatError (bad exception table pcs), not a VerifyError.
    pub format: bool,
}

#[derive(Debug, Clone)]
pub(crate) enum Reason {
    Bytecode,
    /// A type, and the type it should have been: a VType printed, or
    /// HotSpot's name for a kind of type ("reference type").
    WrongType(VType, Origin, Option<(String, Origin)>),
    Flags,
    BadCp(u16),
    BadLocal(usize),
    StackSize,
    Overflow,
    Underflow,
    MissingMap,
    BadMap,
    None,
}

pub(crate) type Check<T> = Result<T, Box<Fail>>;

impl Fail {
    pub fn new(
        message: impl Into<String>,
        bci: usize,
        reason: Reason,
    ) -> Box<Fail> {
        Box::new(Fail {
            message: message.into(),
            bci: Some(bci),
            reason,
            frame: None,
            map: None,
            format: false,
        })
    }

    /// The current frame, as it was when the instruction started.
    pub fn with(mut self: Box<Self>, frame: &Frame) -> Box<Fail> {
        let mut f = frame.clone();
        f.sp = f.mark;
        self.frame = Some(f);
        self
    }

    pub fn with_map(mut self: Box<Self>, map: &Frame) -> Box<Fail> {
        self.map = Some(map.clone());
        self
    }
}

impl Frame {
    /// A frame with these locals (padded with top) and an empty stack.
    pub fn new(
        locals: Vec<VType>,
        max_locals: usize,
        max_stack: usize,
    ) -> Frame {
        let locals_size = locals.len();
        let mut locals = locals;
        locals.resize(max_locals.max(locals_size), VType::Top);
        Frame {
            offset: 0,
            this_uninit: locals.contains(&VType::UninitThis),
            locals,
            locals_size,
            stack: vec![VType::Top; max_stack],
            sp: 0,
            mark: 0,
        }
    }

    /// The operand stack, bottom first.
    pub fn stack(&self) -> &[VType] {
        &self.stack[..self.sp]
    }

    pub fn push(&mut self, t: VType) -> Check<()> {
        if self.sp >= self.stack.len() {
            let e = Fail::new(
                "Operand stack overflow",
                self.offset,
                Reason::Overflow,
            );
            return Err(e.with(self));
        }
        self.stack[self.sp] = t;
        self.sp += 1;
        Ok(())
    }

    /// Pushes a value: two slots for a long or double.
    pub fn push_value(&mut self, t: VType) -> Check<()> {
        let second = match t {
            VType::Long => Some(VType::Long2),
            VType::Double => Some(VType::Double2),
            _ => None,
        };
        if second.is_some() && self.sp + 1 >= self.stack.len() {
            let e = Fail::new(
                "Operand stack overflow",
                self.offset,
                Reason::Overflow,
            );
            return Err(e.with(self));
        }
        self.push(t)?;
        if let Some(s) = second {
            self.push(s)?;
        }
        Ok(())
    }

    /// Pops whatever is on top.
    pub fn pop_any(&mut self) -> Check<VType> {
        if self.sp == 0 {
            let e = Fail::new(
                "Operand stack underflow",
                self.offset,
                Reason::Underflow,
            );
            return Err(e.with(self));
        }
        self.sp -= 1;
        Ok(self.stack[self.sp].clone())
    }

    /// The top-of-stack origin for an error about the value just popped.
    pub fn top_origin(&self) -> Origin {
        Origin::Stack(self.sp)
    }

    pub fn local(&self, i: usize) -> Check<&VType> {
        self.locals.get(i).ok_or_else(|| {
            Fail::new(
                "Local variable table overflow",
                self.offset,
                Reason::BadLocal(i),
            )
        })
    }

    /// Sets local `i`, and spoils the long or double it overwrites half
    /// of (JVMS 4.10.1.4, modifyLocalVariable).
    pub fn set_local(&mut self, i: usize, t: VType) -> Check<()> {
        let cat2 = t.is_cat2();
        let n = if cat2 { 2 } else { 1 };
        if i + n > self.locals.len() {
            return Err(Fail::new(
                "Local variable table overflow",
                self.offset,
                Reason::BadLocal(i),
            ));
        }
        if self.locals[i + n - 1].is_cat2()
            && let Some(t) = self.locals.get_mut(i + n)
        {
            *t = VType::Top;
        }
        if self.locals[i].is_cat2_2nd() {
            self.locals[i - 1] = VType::Top;
        }
        let second = match t {
            VType::Long => Some(VType::Long2),
            VType::Double => Some(VType::Double2),
            _ => None,
        };
        self.locals[i] = t;
        if let Some(s) = second {
            self.locals[i + 1] = s;
        }
        self.locals_size = self.locals_size.max(i + n);
        Ok(())
    }

    /// Every `old` in the locals and on the stack becomes `new`: what a
    /// constructor call does to the object it initializes.
    pub fn replace(&mut self, old: &VType, new: &VType) {
        let sp = self.sp;
        for t in self.locals.iter_mut().chain(self.stack[..sp].iter_mut()) {
            if t == old {
                *t = new.clone();
            }
        }
    }

    /// HotSpot's StackMapFrame::print_on, at `indent` spaces.
    pub fn print(&self, out: &mut String, indent: usize) {
        let pad = " ".repeat(indent);
        let flags = if self.this_uninit {
            " flagThisUninit"
        } else {
            ""
        };
        let list = |v: &[VType]| {
            v.iter()
                .map(|t| format!(" {t}"))
                .collect::<Vec<_>>()
                .join(",")
        };
        let _ = writeln!(out, "{pad}bci: @{}", self.offset);
        let _ = writeln!(out, "{pad}flags: {{{flags} }}");
        let locals = list(&self.locals[..self.locals_size]);
        let _ = writeln!(out, "{pad}locals: {{{locals} }}");
        let _ = writeln!(out, "{pad}stack: {{{} }}", list(self.stack()));
    }
}

/// HotSpot's outputStream::print_data for the bytecode: rows of 16 bytes
/// in pairs, at offsets in hex, the last row padded with spaces.
pub(crate) fn hex_dump(out: &mut String, code: &[u8], indent: usize) {
    let limit = (code.len() + 16) / 16 * 16;
    for i in 0..limit {
        if i % 16 == 0 {
            let _ = write!(out, "{}{i:07x}:", " ".repeat(indent));
        }
        if i % 2 == 0 {
            out.push(' ');
        }
        match code.get(i) {
            Some(b) => {
                let _ = write!(out, "{b:02x}");
            }
            None => out.push_str("  "),
        }
        if (i + 1) % 16 == 0 {
            out.push('\n');
        }
    }
}

impl Origin {
    fn describe(&self) -> String {
        match self {
            Origin::Local(i) => format!(" (current frame, locals[{i}])"),
            Origin::Stack(i) => format!(" (current frame, stack[{i}])"),
            Origin::MapLocal(i) => format!(" (stack map, locals[{i}])"),
            Origin::MapStack(i) => format!(" (stack map, stack[{i}])"),
            Origin::Pool(i) => format!(" (constant pool {i})"),
            Origin::Sig => " (from method signature)".to_string(),
            Origin::Implicit => String::new(),
        }
    }
}

impl Reason {
    /// The line under "Reason:" (ErrorContext::reason_details).
    pub fn text(&self) -> String {
        match self {
            Reason::Bytecode => "Error exists in the bytecode".into(),
            Reason::WrongType(t, o, Some((e, eo))) => format!(
                "Type {t}{} is not assignable to {e}{}",
                o.describe(),
                eo.describe()
            ),
            Reason::WrongType(t, o, None) => {
                format!("Invalid type: {t}{}", o.describe())
            }
            Reason::Flags => {
                "Current frame's flags are not assignable to stack map \
                 frame's."
                    .into()
            }
            Reason::BadCp(i) => format!("Constant pool index {i} is invalid"),
            Reason::BadLocal(i) => format!("Local index {i} is invalid"),
            Reason::StackSize => {
                "Current frame's stack size doesn't match stackmap.".into()
            }
            Reason::Overflow => "Exceeded max stack size.".into(),
            Reason::Underflow => "Attempt to pop empty stack.".into(),
            Reason::MissingMap => {
                "Expected stackmap frame at this location.".into()
            }
            Reason::BadMap => "Invalid stackmap specification.".into(),
            Reason::None => String::new(),
        }
    }
}

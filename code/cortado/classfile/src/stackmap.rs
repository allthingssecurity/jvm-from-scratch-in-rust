//! The StackMapTable attribute (JVMS 4.7.4): the types of the locals and
//! the operand stack at the start of some instructions, written as deltas
//! from the frame before. Chapter 9's verifier checks code against them.
use crate::constant::{CLASS, ConstantPool};
use crate::error::{Reason, Result};
use crate::reader::Reader;

/// A verification type (JVMS 4.10.1.2), as written in a frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VType {
    Top,
    Integer,
    Float,
    Double,
    Long,
    Null,
    UninitializedThis,
    /// A class, array or interface type: a Class constant.
    Object(u16),
    /// The result of the `new` instruction at this code offset, before
    /// its constructor has run.
    Uninitialized(u16),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameKind {
    /// Same locals as the previous frame, empty stack (types 0-63, 251).
    Same,
    /// Same locals, one stack item (types 64-127, 247).
    SameLocals1Stack(VType),
    /// The last 1 to 3 locals are gone, empty stack (types 248-250).
    Chop(u8),
    /// 1 to 3 more locals, empty stack (types 252-254).
    Append(Vec<VType>),
    /// Everything spelled out (type 255).
    Full {
        locals: Vec<VType>,
        stack: Vec<VType>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub frame_type: u8,
    pub offset_delta: u16,
    pub kind: FrameKind,
}

pub fn parse(r: &mut Reader, pool: &ConstantPool) -> Result<Vec<Frame>> {
    let n = r.u2()?;
    (0..n).map(|_| frame(r, pool)).collect()
}

fn frame(r: &mut Reader, pool: &ConstantPool) -> Result<Frame> {
    let at = r.offset();
    let t = r.u1()?;
    let (offset_delta, kind) = match t {
        0..=63 => (u16::from(t), FrameKind::Same),
        64..=127 => (
            u16::from(t - 64),
            FrameKind::SameLocals1Stack(vtype(r, pool)?),
        ),
        247 => (r.u2()?, FrameKind::SameLocals1Stack(vtype(r, pool)?)),
        248..=250 => (r.u2()?, FrameKind::Chop(251 - t)),
        251 => (r.u2()?, FrameKind::Same),
        252..=254 => {
            let d = r.u2()?;
            let locals: Result<Vec<_>> =
                (0..t - 251).map(|_| vtype(r, pool)).collect();
            (d, FrameKind::Append(locals?))
        }
        255 => {
            let d = r.u2()?;
            let locals = vtypes(r, pool)?;
            let stack = vtypes(r, pool)?;
            (d, FrameKind::Full { locals, stack })
        }
        _ => {
            let why = Reason::Invalid("reserved stack map frame type");
            return Err(crate::error::Error::new(at, why));
        }
    };
    Ok(Frame {
        frame_type: t,
        offset_delta,
        kind,
    })
}

fn vtypes(r: &mut Reader, pool: &ConstantPool) -> Result<Vec<VType>> {
    let n = r.u2()?;
    (0..n).map(|_| vtype(r, pool)).collect()
}

fn vtype(r: &mut Reader, pool: &ConstantPool) -> Result<VType> {
    let at = r.offset();
    Ok(match r.u1()? {
        0 => VType::Top,
        1 => VType::Integer,
        2 => VType::Float,
        3 => VType::Double,
        4 => VType::Long,
        5 => VType::Null,
        6 => VType::UninitializedThis,
        7 => VType::Object(r.index(pool, CLASS)?),
        8 => VType::Uninitialized(r.u2()?),
        _ => {
            let why = Reason::Invalid("bad verification type tag");
            return Err(crate::error::Error::new(at, why));
        }
    })
}

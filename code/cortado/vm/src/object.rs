//! How objects and arrays are laid out in the heap, and how a field or
//! element of each Java type is read into a slot and written back.
//!
//! An object starts with an 8-byte header, then its fields:
//!
//! ```text
//!  0      4      8                                 instance_size
//!  +------+------+-------------------------- ... --+
//!  | mark | class|  fields, largest first          |
//!  +------+------+-------------------------- ... --+
//! ```
//!
//! `mark` is 0 for now (chapter 13 keeps the collector's bits there);
//! `class` is the index of the object's class in the VM's class table.
//! An array has its length (an int) at 8 and its elements after it, at 12,
//! or at 16 for longs and doubles so that they stay 8-byte aligned.
use crate::heap::{Heap, Ref};
use classfile::descriptor::FieldType;

pub const MARK: usize = 0;
pub const CLASS: usize = 4;
pub const HEADER: usize = 8;
pub const LENGTH: usize = 8;

/// What a field or array element holds, and so how many bytes it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Boolean,
    Byte,
    Char,
    Short,
    Int,
    Float,
    Long,
    Double,
    Ref,
}

impl Kind {
    pub fn of(t: &FieldType) -> Kind {
        match t {
            FieldType::Boolean => Kind::Boolean,
            FieldType::Byte => Kind::Byte,
            FieldType::Char => Kind::Char,
            FieldType::Short => Kind::Short,
            FieldType::Int => Kind::Int,
            FieldType::Float => Kind::Float,
            FieldType::Long => Kind::Long,
            FieldType::Double => Kind::Double,
            FieldType::Object(_) | FieldType::Array(_) => Kind::Ref,
        }
    }

    /// JVMS Table 6.5.newarray-A: newarray's element type codes.
    pub fn from_atype(atype: u8) -> Option<Kind> {
        Some(match atype {
            4 => Kind::Boolean,
            5 => Kind::Char,
            6 => Kind::Float,
            7 => Kind::Double,
            8 => Kind::Byte,
            9 => Kind::Short,
            10 => Kind::Int,
            11 => Kind::Long,
            _ => return None,
        })
    }

    /// Bytes in the heap. A reference is a 32-bit offset (heap.rs).
    pub fn size(self) -> usize {
        match self {
            Kind::Boolean | Kind::Byte => 1,
            Kind::Char | Kind::Short => 2,
            Kind::Int | Kind::Float | Kind::Ref => 4,
            Kind::Long | Kind::Double => 8,
        }
    }

    /// Operand stack slots a value takes: 2 for long and double.
    pub fn slots(self) -> usize {
        match self {
            Kind::Long | Kind::Double => 2,
            _ => 1,
        }
    }

    /// The descriptor letter of an array of this kind: `[I` for Int.
    pub fn letter(self) -> char {
        match self {
            Kind::Boolean => 'Z',
            Kind::Byte => 'B',
            Kind::Char => 'C',
            Kind::Short => 'S',
            Kind::Int => 'I',
            Kind::Float => 'F',
            Kind::Long => 'J',
            Kind::Double => 'D',
            Kind::Ref => 'L',
        }
    }
}

/// Where the elements of an array of `kind` start.
pub fn array_base(kind: Kind) -> usize {
    if kind.size() == 8 { 16 } else { 12 }
}

/// Places fields after `start` (the end of the superclass's fields, or
/// the header): largest first, each aligned to its size, so no field
/// straddles an 8-byte word. Returns each field's offset, in the order
/// given, and the end of the last field.
pub fn layout(start: usize, kinds: &[Kind]) -> (Vec<usize>, usize) {
    let mut order: Vec<usize> = (0..kinds.len()).collect();
    // A stable sort keeps declaration order among fields of one size.
    order.sort_by_key(|&i| std::cmp::Reverse(kinds[i].size()));
    let mut offsets = vec![0; kinds.len()];
    let mut end = start;
    for i in order {
        let size = kinds[i].size();
        let at = end.next_multiple_of(size);
        offsets[i] = at;
        end = at + size;
    }
    (offsets, end)
}

/// Reads a field or element of `kind` at `r + off` as a slot value: ints
/// and the smaller types widened to int as JVMS 2.11.1 says (byte and
/// short sign-extended, char and boolean zero-extended).
#[inline(always)]
pub fn load(h: &Heap, r: Ref, off: usize, kind: Kind) -> u64 {
    let int = |v: i32| u64::from(v as u32);
    match kind {
        Kind::Boolean => u64::from(h.get::<u8>(r, off)),
        Kind::Byte => int(i32::from(h.get::<i8>(r, off))),
        Kind::Char => u64::from(h.get::<u16>(r, off)),
        Kind::Short => int(i32::from(h.get::<i16>(r, off))),
        Kind::Int => int(h.get::<i32>(r, off)),
        Kind::Float => u64::from(h.get::<f32>(r, off).to_bits()),
        Kind::Long => h.get::<i64>(r, off) as u64,
        Kind::Double => h.get::<f64>(r, off).to_bits(),
        Kind::Ref => u64::from(h.get::<u32>(r, off)),
    }
}

/// `load` for a volatile field (chapter 15): a sequentially consistent
/// read. On x86-64 the same `mov` as a plain one.
#[inline(always)]
pub fn load_volatile(h: &Heap, r: Ref, off: usize, kind: Kind) -> u64 {
    let int = |v: i32| u64::from(v as u32);
    match kind {
        Kind::Boolean => u64::from(h.get_volatile::<u8>(r, off)),
        Kind::Byte => int(i32::from(h.get_volatile::<i8>(r, off))),
        Kind::Char => u64::from(h.get_volatile::<u16>(r, off)),
        Kind::Short => int(i32::from(h.get_volatile::<i16>(r, off))),
        Kind::Int | Kind::Float | Kind::Ref => {
            u64::from(h.get_volatile::<u32>(r, off))
        }
        Kind::Long | Kind::Double => h.get_volatile::<i64>(r, off) as u64,
    }
}

/// `store` for a volatile field: a sequentially consistent write, which
/// no later read of this thread may pass. On x86-64 an `xchg`: the
/// StoreLoad barrier, the only one x86 needs (chapter 15).
#[inline(always)]
pub fn store_volatile(h: &Heap, r: Ref, off: usize, kind: Kind, v: u64) {
    match kind {
        Kind::Boolean => h.put_volatile::<u8>(r, off, v as u8 & 1),
        Kind::Byte => h.put_volatile::<u8>(r, off, v as u8),
        Kind::Char | Kind::Short => h.put_volatile::<u16>(r, off, v as u16),
        Kind::Int | Kind::Float => h.put_volatile::<u32>(r, off, v as u32),
        Kind::Ref => {
            h.put_volatile::<u32>(r, off, v as u32);
            h.dirty(r);
        }
        Kind::Long | Kind::Double => h.put_volatile::<i64>(r, off, v as i64),
    }
}

/// Writes a slot value into a field or element of `kind`, truncating an
/// int to the field's size. A boolean keeps only its lowest bit (JVMS 6.5
/// putfield and bastore: "narrowed by taking the bitwise AND of value
/// and 1").
#[inline(always)]
pub fn store(h: &Heap, r: Ref, off: usize, kind: Kind, v: u64) {
    match kind {
        Kind::Boolean => h.put::<u8>(r, off, v as u8 & 1),
        Kind::Byte => h.put::<u8>(r, off, v as u8),
        Kind::Char | Kind::Short => h.put::<u16>(r, off, v as u16),
        Kind::Int | Kind::Float => h.put::<u32>(r, off, v as u32),
        // The write barrier (chapter 14): the object's card is dirty.
        Kind::Ref => h.put_ref(r, off, v as u32),
        Kind::Long | Kind::Double => h.put::<i64>(r, off, v as i64),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn largest_fields_first_each_aligned() {
        use Kind::*;
        // The probe's Point: byte tag; int x; long id; Object next;
        // boolean seen.
        let (off, end) = layout(HEADER, &[Byte, Int, Long, Ref, Boolean]);
        assert_eq!(off, [24, 16, 8, 20, 25]);
        assert_eq!(end, 26);
        // A subclass starts where its superclass's fields end.
        let (off, end) = layout(26, &[Int, Byte]);
        assert_eq!((off, end), (vec![28, 32], 33));
    }

    #[test]
    fn booleans_keep_one_bit_and_bytes_sign_extend() {
        let h = Heap::new(64, 64);
        let r = h.alloc(16).unwrap();
        store(&h, r, 0, Kind::Boolean, 3);
        assert_eq!(load(&h, r, 0, Kind::Boolean), 1);
        store(&h, r, 1, Kind::Byte, 200);
        assert_eq!(load(&h, r, 1, Kind::Byte) as i32, -56);
        store(&h, r, 2, Kind::Char, u64::from(-1i32 as u32));
        assert_eq!(load(&h, r, 2, Kind::Char), 65535);
        store(&h, r, 8, Kind::Long, -7i64 as u64);
        assert_eq!(load(&h, r, 8, Kind::Long) as i64, -7);
    }
}

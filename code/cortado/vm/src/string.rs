//! java.lang.String objects. Since JDK 9 a String keeps its characters
//! in a byte[] and says in `coder` how to read it (JEP 254, compact
//! strings): LATIN1, one byte per char, when every char is below 256,
//! else UTF16, two bytes per char in the machine's byte order. The
//! JDK's code relies on the choice being made the same way every time:
//! String.equals compares the coders before the bytes.
use crate::abort::Abort;
use crate::class::Loader;
use crate::heap::Ref;
use crate::object::{self, Kind};
use crate::runtime::Vm;

pub(crate) const STRING: &str = "java/lang/String";
const LATIN1: u8 = 0;
const UTF16: u8 = 1;

impl Vm {
    /// A new String with the text of `s`.
    pub(crate) fn new_string(&mut self, s: &str) -> Result<Ref, Abort> {
        let units: Vec<u16> = s.encode_utf16().collect();
        self.new_string_units(&units)
    }

    /// A new String of these UTF-16 units, compact if it can be
    /// (String's own constructors choose the same way).
    pub(crate) fn new_string_units(
        &mut self,
        units: &[u16],
    ) -> Result<Ref, Abort> {
        let string = self.load_with(Loader::Boot, STRING)?;
        self.link(string)?;
        let latin1 = units.iter().all(|&u| u < 256);
        let bytes: Vec<u8> = if latin1 {
            units.iter().map(|&u| u as u8).collect()
        } else {
            // x86-64 is little-endian: StringUTF16 puts the low byte
            // first (its HI_BYTE_SHIFT is 0).
            units.iter().flat_map(|u| u.to_le_bytes()).collect()
        };
        let value = self.new_bytes(&bytes)?;
        let s = self.new_object(string)?;
        self.heap.put_ref(s, self.off(STRING, "value"), value);
        let coder = if latin1 { LATIN1 } else { UTF16 };
        self.heap.put::<u8>(s, self.off(STRING, "coder"), coder);
        Ok(s)
    }

    /// A byte[] holding `bytes`.
    pub(crate) fn new_bytes(&mut self, bytes: &[u8]) -> Result<Ref, Abort> {
        let class = self.array_class(Loader::Boot, "[B")?;
        let a = self.new_array(class, bytes.len() as i32)?;
        let base = object::array_base(Kind::Byte);
        for (i, &b) in bytes.iter().enumerate() {
            self.heap.put::<u8>(a, base + i, b);
        }
        Ok(a)
    }

    /// The UTF-16 units of String `s`.
    pub(crate) fn string_units(&self, s: Ref) -> Vec<u16> {
        let value = self.heap.get::<u32>(s, self.off(STRING, "value"));
        let coder = self.heap.get::<u8>(s, self.off(STRING, "coder"));
        let n = self.heap.get::<i32>(value, object::LENGTH) as usize;
        let base = object::array_base(Kind::Byte);
        let byte = |i: usize| self.heap.get::<u8>(value, base + i);
        if coder == LATIN1 {
            (0..n).map(|i| u16::from(byte(i))).collect()
        } else {
            (0..n / 2)
                .map(|i| u16::from_le_bytes([byte(2 * i), byte(2 * i + 1)]))
                .collect()
        }
    }

    /// String `s` as Rust text (a lone surrogate becomes U+FFFD).
    pub fn string(&self, s: Ref) -> String {
        String::from_utf16_lossy(&self.string_units(s))
    }

    /// The one String with these units in the VM's table: what `ldc`
    /// pushes for a literal (JVMS 5.1: the same literal is the same
    /// object everywhere) and what String.intern returns.
    pub(crate) fn intern_units(&mut self, units: &[u16]) -> Result<Ref, Abort> {
        if let Some(&s) = self.interned.lock().unwrap().get(units) {
            return Ok(s);
        }
        let s = self.new_string_units(units)?;
        // Another thread may have interned the same text meanwhile: JVMS
        // 5.1 wants one String, the first.
        let mut table = self.interned.lock().unwrap();
        Ok(*table.entry(units.into()).or_insert(s))
    }

    pub(crate) fn intern(&mut self, s: &str) -> Result<Ref, Abort> {
        let units: Vec<u16> = s.encode_utf16().collect();
        self.intern_units(&units)
    }
}

//! Where things are in a class file's bytes: each method's max_stack and
//! max_locals, code array, exception table and StackMapTable (JVMS 4.7.3,
//! 4.7.4). The verifier fuzzer changes bytes only there and never changes
//! a length, so the mutated file still parses and reaches the verifier.
use std::ops::Range;

/// One Code attribute.
#[derive(Debug, Clone)]
pub struct CodeAt {
    /// The u2 max_stack; max_locals follows it.
    pub max_stack: usize,
    pub code: Range<usize>,
    /// exception_table: 8 bytes an entry.
    pub handlers: Range<usize>,
    /// The StackMapTable's frames, after its number_of_entries.
    pub stackmap: Option<Range<usize>>,
}

struct Cur<'a> {
    b: &'a [u8],
    at: usize,
}

impl Cur<'_> {
    fn skip(&mut self, n: usize) -> Option<Range<usize>> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.b.len())?;
        let r = self.at..end;
        self.at = end;
        Some(r)
    }
    fn u2(&mut self) -> Option<usize> {
        let r = self.skip(2)?;
        Some(usize::from(u16::from_be_bytes([
            self.b[r.start],
            self.b[r.start + 1],
        ])))
    }
    fn u4(&mut self) -> Option<usize> {
        let r = self.skip(4)?;
        let w = [
            self.b[r.start],
            self.b[r.start + 1],
            self.b[r.start + 2],
            self.b[r.start + 3],
        ];
        Some(u32::from_be_bytes(w) as usize)
    }
}

/// The Code attributes of every method, or None if the file is not a
/// well-formed class file at this level of detail.
pub fn code_ranges(b: &[u8]) -> Option<Vec<CodeAt>> {
    let mut c = Cur { b, at: 8 };
    let count = c.u2()?;
    let mut utf8: Vec<Option<Range<usize>>> = vec![None; count.max(1)];
    let mut i = 1;
    while i < count {
        let tag = b.get(c.at).copied()?;
        c.at += 1;
        match tag {
            1 => {
                let n = c.u2()?;
                utf8[i] = Some(c.skip(n)?);
            }
            3 | 4 | 9 | 10 | 11 | 12 | 17 | 18 => {
                c.skip(4)?;
            }
            5 | 6 => {
                c.skip(8)?;
                i += 1;
            }
            7 | 8 | 16 | 19 | 20 => {
                c.skip(2)?;
            }
            15 => {
                c.skip(3)?;
            }
            _ => return None,
        }
        i += 1;
    }
    let name = |c: &mut Cur<'_>| -> Option<&[u8]> {
        let i = c.u2()?;
        let r = utf8.get(i)?.clone()?;
        Some(&b[r])
    };
    c.skip(6)?;
    let n = c.u2()?;
    c.skip(2 * n)?;
    let n = c.u2()?;
    for _ in 0..n {
        c.skip(6)?;
        let k = c.u2()?;
        for _ in 0..k {
            c.skip(2)?;
            let len = c.u4()?;
            c.skip(len)?;
        }
    }
    let mut v = Vec::new();
    let n = c.u2()?;
    for _ in 0..n {
        c.skip(6)?;
        let k = c.u2()?;
        for _ in 0..k {
            let is_code = name(&mut c)? == b"Code";
            let len = c.u4()?;
            let end = c.at.checked_add(len)?;
            if is_code {
                v.push(code_at(&mut c, &name)?);
            }
            c.at = end;
        }
    }
    Some(v)
}

fn code_at<'a>(
    c: &mut Cur<'a>,
    name: &dyn Fn(&mut Cur<'a>) -> Option<&'a [u8]>,
) -> Option<CodeAt> {
    let max_stack = c.at;
    c.skip(4)?;
    let len = c.u4()?;
    let code = c.skip(len)?;
    let n = c.u2()?;
    let handlers = c.skip(8 * n)?;
    let mut stackmap = None;
    let k = c.u2()?;
    for _ in 0..k {
        let is_map = name(c)? == b"StackMapTable";
        let len = c.u4()?;
        let body = c.skip(len)?;
        if is_map && body.len() >= 2 {
            stackmap = Some(body.start + 2..body.end);
        }
    }
    Some(CodeAt {
        max_stack,
        code,
        handlers,
        stackmap,
    })
}

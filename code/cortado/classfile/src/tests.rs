//! Hand-made class files, valid and broken. Every broken one must come
//! back as an Error that names the right offset, never as a panic.
use crate::{Attribute, ClassFile, Reason};

fn utf8(s: &[u8]) -> Vec<u8> {
    let mut v = vec![1];
    v.extend_from_slice(&(s.len() as u16).to_be_bytes());
    v.extend_from_slice(s);
    v
}

fn u2(tag: u8, a: u16) -> Vec<u8> {
    let mut v = vec![tag];
    v.extend_from_slice(&a.to_be_bytes());
    v
}

/// The pool of the class below: A extends java/lang/Object, method m()V.
fn pool() -> Vec<Vec<u8>> {
    vec![
        utf8(b"A"),                // #1
        u2(7, 1),                  // #2 Class A
        utf8(b"java/lang/Object"), // #3
        u2(7, 3),                  // #4 Class java/lang/Object
        utf8(b"m"),                // #5
        utf8(b"()V"),              // #6
        utf8(b"Code"),             // #7
    ]
}

/// Everything after the pool: `public class A { static void m() {} }`
/// with one Code attribute holding `return`.
fn body() -> Vec<u8> {
    let mut b = vec![0x00, 0x21, 0, 2, 0, 4, 0, 0, 0, 0]; // flags, this,
    // super, no interfaces, no fields
    b.extend_from_slice(&[0, 1, 0x00, 0x08, 0, 5, 0, 6, 0, 1]); // m()V
    b.extend_from_slice(&[0, 7, 0, 0, 0, 13]); // "Code", length 13
    b.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1, 0xb1, 0, 0, 0, 0]);
    b.extend_from_slice(&[0, 0]); // no class attributes
    b
}

fn class_file(pool: &[Vec<u8>], count: usize, body: &[u8]) -> Vec<u8> {
    let mut v = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 65];
    v.extend_from_slice(&(count as u16).to_be_bytes());
    pool.iter().for_each(|e| v.extend_from_slice(e));
    v.extend_from_slice(body);
    v
}

fn good() -> Vec<u8> {
    class_file(&pool(), pool().len() + 1, &body())
}

/// Offset of the first byte after the constant pool.
fn body_start() -> usize {
    10 + pool().iter().map(Vec::len).sum::<usize>()
}

fn reason(bytes: &[u8]) -> (usize, Reason) {
    let e = ClassFile::parse(bytes).expect_err("must be rejected");
    (e.offset, e.reason)
}

#[test]
fn a_minimal_class_parses() {
    let c = ClassFile::parse(&good()).unwrap();
    assert_eq!(c.name(), "A");
    assert_eq!(c.super_name(), Some("java/lang/Object"));
    assert_eq!(c.methods.len(), 1);
    let Attribute::Code(code) = &c.methods[0].attributes[0] else {
        panic!("no Code attribute");
    };
    assert_eq!(code.code, [0xb1]);
}

#[test]
fn every_truncation_is_an_error() {
    let g = good();
    for n in 0..g.len() {
        let (_, r) = reason(&g[..n]);
        assert!(matches!(r, Reason::Truncated { .. }), "{n}: {r:?}");
    }
}

#[test]
fn bytes_after_the_end_are_an_error() {
    let mut g = good();
    let end = g.len();
    g.push(0);
    assert_eq!(reason(&g), (end, Reason::ExtraBytes(1)));
}

#[test]
fn magic_and_version() {
    let mut g = good();
    g[0] = 0xcb;
    assert_eq!(reason(&g), (0, Reason::BadMagic(0xcbfebabe)));
    let mut g = good();
    g[7] = 66; // Java 22
    let v = Reason::UnsupportedVersion {
        major: 66,
        minor: 0,
    };
    assert_eq!(reason(&g), (4, v));
    let mut g = good();
    g[5] = 3; // 65.3: neither 0 nor 65535
    assert!(matches!(reason(&g).1, Reason::UnsupportedVersion { .. }));
}

#[test]
fn bad_constant_pool_indexes() {
    let at = body_start() + 2; // this_class
    let mut g = good();
    g[at + 1] = 9; // past the end of the pool
    let want = Reason::BadIndex {
        index: 9,
        want: "a Class",
    };
    assert_eq!(reason(&g), (at, want));
    let mut g = good();
    g[at + 1] = 1; // #1 is a Utf8, not a Class
    let want = Reason::BadIndex {
        index: 1,
        want: "a Class",
    };
    assert_eq!(reason(&g), (at, want));
    // A Class entry whose name points at an Integer.
    let mut p = pool();
    p[1] = u2(7, 8);
    p.push(vec![3, 0, 0, 0, 42]); // #8 Integer 42
    let g = class_file(&p, p.len() + 1, &body());
    let want = Reason::BadIndex {
        index: 8,
        want: "a Utf8",
    };
    assert_eq!(reason(&g), (14, want)); // the Class entry's tag byte
}

#[test]
fn bad_modified_utf8() {
    for (bad, i) in [
        (&b"A\x00"[..], 1),            // a zero byte
        (&b"\xf0\x9f\x98\x80"[..], 0), // standard 4-byte UTF-8
        (&b"A\xc3"[..], 2),            // cut short
        (&b"\x80"[..], 0),             // a continuation byte alone
    ] {
        let mut p = pool();
        p[0] = utf8(bad);
        let g = class_file(&p, p.len() + 1, &body());
        // The Utf8 entry's bytes start at 13: tag at 10, length at 11.
        assert_eq!(reason(&g), (13 + i, Reason::BadUtf8));
    }
}

#[test]
fn bad_tags_and_wide_constants() {
    let mut p = pool();
    p.push(vec![2, 0, 0]); // tag 2 is unused
    let g = class_file(&p, p.len() + 1, &body());
    assert_eq!(reason(&g).1, Reason::BadTag(2));
    // A Long takes two slots, so it cannot be the last entry.
    let mut p = pool();
    p.push(vec![5, 0, 0, 0, 0, 0, 0, 0, 1]);
    let g = class_file(&p, p.len() + 1, &body());
    let r = Reason::Invalid("Long or Double in last slot");
    assert_eq!(reason(&g).1, r);
}

#[test]
fn attribute_lengths_are_enforced() {
    let len_at = body_start() + 10 + 10 + 2; // the Code attribute's length
    let mut g = good();
    g[len_at + 3] = 12; // one byte short: Code runs out of bytes
    assert!(matches!(reason(&g).1, Reason::Truncated { .. }));
    let mut g = good();
    g[len_at + 3] = 14; // one byte long: one byte left unread
    assert_eq!(reason(&g).1, Reason::ExtraBytes(1));
}

#[test]
fn bad_descriptor() {
    let mut p = pool();
    p[5] = utf8(b"(V)V");
    let g = class_file(&p, p.len() + 1, &body());
    assert_eq!(reason(&g).1, Reason::BadDescriptor("(V)V".into()));
}

#[test]
fn a_member_reference_needs_a_good_descriptor() {
    // Chapter 19: a Methodref to m:(L)V passed the parser, and the
    // verifier, taking `(L)V` apart, read past its end and panicked.
    let mut p = pool();
    p.push(utf8(b"(L)V")); // #8
    p.push(vec![12, 0, 5, 0, 8]); // #9 NameAndType m:(L)V
    p.push(vec![10, 0, 2, 0, 9]); // #10 Methodref A.m:(L)V
    let g = class_file(&p, p.len() + 1, &body());
    assert_eq!(reason(&g).1, Reason::BadDescriptor("(L)V".into()));
    // The same name and type through a Fieldref: not a field descriptor.
    p[9] = vec![9, 0, 2, 0, 9];
    let g = class_file(&p, p.len() + 1, &body());
    assert_eq!(reason(&g).1, Reason::BadDescriptor("(L)V".into()));
}

#[test]
fn a_class_name_may_hold_a_parenthesis() {
    // Chapter 19: the verifier fuzzer turned java/lang/String into
    // java)lang/String in a descriptor. That is a legal class name (JVMS
    // 4.2.2), so the descriptor is good, and the parameters end at the
    // second `)`, not the first.
    let d = "(Ljava/lang/String;Ljava)lang/String;)Ljava/lang/String;";
    assert!(crate::descriptor::method(d).is_some());
    assert_eq!(
        crate::descriptor::split(d),
        Some(("Ljava/lang/String;Ljava)lang/String;", "Ljava/lang/String;"))
    );
    assert_eq!(crate::descriptor::split("()V"), Some(("", "V")));
    assert_eq!(crate::descriptor::split("(L)V"), None);
}

#[test]
fn invokedynamic_needs_a_bootstrap_method() {
    let mut p = pool();
    p.push(vec![12, 0, 5, 0, 6]); // #8 NameAndType m:()V
    p.push(vec![18, 0, 0, 0, 8]); // #9 InvokeDynamic #0:#8
    let g = class_file(&p, p.len() + 1, &body());
    let r = Reason::Invalid("bootstrap method index out of range");
    assert_eq!(reason(&g).1, r);
}

#[test]
fn deep_nesting_is_an_error_not_a_stack_overflow() {
    // A class attribute RuntimeVisibleAnnotations holding one annotation
    // whose value is an array of an array of ... 10,000 deep.
    let mut p = pool();
    p.push(utf8(b"RuntimeVisibleAnnotations")); // #8
    p.push(utf8(b"LX;")); // #9
    p.push(utf8(b"v")); // #10
    let mut value = Vec::new();
    for _ in 0..10_000 {
        value.extend_from_slice(&[b'[', 0, 1]);
    }
    value.extend_from_slice(&[b'[', 0, 0]);
    let mut attr = vec![0, 1, 0, 9, 0, 1, 0, 10];
    attr.extend_from_slice(&value);
    let mut b = body();
    b.truncate(b.len() - 2);
    b.extend_from_slice(&[0, 1, 0, 8]);
    b.extend_from_slice(&(attr.len() as u32).to_be_bytes());
    b.extend_from_slice(&attr);
    let g = class_file(&p, p.len() + 1, &b);
    let r = Reason::Invalid("annotations nested too deep");
    assert_eq!(reason(&g).1, r);
}

#[test]
fn every_single_byte_change_is_handled() {
    // Not a fuzzer (chapter 19 has one), but every byte of the file set
    // to six values: each parse must return, Ok or Err.
    let g = good();
    for i in 0..g.len() {
        for v in [0x00, 0x01, 0x7f, 0x80, 0xff, g[i] ^ 0xff] {
            let mut m = g.clone();
            m[i] = v;
            let _ = ClassFile::parse(&m);
        }
    }
}

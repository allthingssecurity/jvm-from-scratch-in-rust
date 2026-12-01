//! The templates, run: small methods in hand-written bytecode, compiled
//! and called with their arguments in a slot array, with no VM around
//! them. Each answer is checked against Java's rules (JVMS 6.5), the
//! edges especially: what x86 does differently is where a template
//! goes wrong.
use crate::cache::run_in_test;
use crate::compile::{Method, compile};
use crate::op::*;
use crate::{BAIL, Const, Ctx, DONE, Env, Field, Helper, Kind};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

/// The safepoint flag the tests' code polls: never set, except in the
/// tests that use their own.
static CLEAR: AtomicU8 = AtomicU8::new(0);

/// A Ctx whose poll flag is clear.
fn ctx() -> Ctx {
    Ctx {
        poll: CLEAR.as_ptr() as u64,
        ..Ctx::default()
    }
}

/// The safepoint helper of the tests: for a pc of 99 or more, BAIL
/// (leave for the interpreter); else count the call and go on (DONE).
static POLLS: AtomicU64 = AtomicU64::new(0);
extern "sysv64" fn count_poll(_: *mut Ctx, arg: u64) -> u64 {
    if arg >> 32 >= 99 {
        return BAIL;
    }
    POLLS.fetch_add(1, Ordering::Relaxed);
    DONE
}

/// An Env for methods that use no constant pool, except constants
/// 1 (int 1000000), 2 (long), 4 (float 1.5) and 5 (double).
struct NoPool;

impl Env for NoPool {
    fn call_slots(&self, _: u8, _: u16) -> Option<(usize, usize)> {
        None
    }
    fn field_slots(&self, _: u16) -> Option<usize> {
        None
    }
    fn constant(&self, index: u16) -> Option<Const> {
        match index {
            1 => Some(Const::Int(1_000_000)),
            2 => Some(Const::Long(-1 << 40)),
            4 => Some(Const::Float(1.5)),
            5 => Some(Const::Double(-0.25)),
            _ => None,
        }
    }
    fn field(&self, _: u8, _: u16) -> Option<Field> {
        None
    }
    fn boolean_array(&self) -> Option<u32> {
        None
    }
    fn helper(&mut self, _: usize, _: usize) -> Option<Helper> {
        None
    }
    fn safepoint(&self) -> usize {
        count_poll as *const () as usize
    }
}

/// Runs `code` with these locals (the arguments first); returns the
/// status, the Ctx and the slots afterwards.
fn run(code: &[u8], locals: &[u64], max_stack: usize) -> (u64, Ctx, Vec<u64>) {
    let m = Method {
        code,
        max_locals: locals.len(),
        max_stack,
    };
    let c = compile(&m, &mut NoPool).expect("compiles");
    let mut slots = locals.to_vec();
    slots.resize(locals.len() + max_stack, 0xdead);
    let mut ctx = ctx();
    let s = run_in_test(&c.code, &mut ctx, &mut slots);
    (s, ctx, slots)
}

fn int(v: i32) -> u64 {
    u64::from(v as u32)
}

/// `static int f(int a, int b) { return a OP b; }`
fn binop(op: u8, a: i32, b: i32) -> u64 {
    let (s, _, slots) =
        run(&[ILOAD_0, ILOAD_1, op, IRETURN], &[int(a), int(b)], 2);
    assert_eq!(s, DONE);
    slots[0]
}

fn lbinop(op: u8, a: i64, b: i64) -> i64 {
    let code = [LLOAD_0, LLOAD_2, op, LRETURN];
    let (s, _, slots) = run(&code, &[a as u64, 0, b as u64, 0], 4);
    assert_eq!(s, DONE);
    slots[0] as i64
}

#[test]
fn int_arithmetic_wraps_and_stays_zero_extended() {
    assert_eq!(binop(IADD, i32::MAX, 1), int(i32::MIN));
    assert_eq!(binop(ISUB, 3, 5), int(-2)); // upper half 0
    assert_eq!(binop(IMUL, 65536, 65536), 0);
    assert_eq!(binop(IAND, -1, 0xf0), 0xf0);
    assert_eq!(binop(IXOR, -1, 0), int(-1));
}

#[test]
fn division_follows_the_jvms_not_x86() {
    assert_eq!(binop(IDIV, -7, 2), int(-3)); // toward zero
    assert_eq!(binop(IREM, -7, 2), int(-1));
    // x86's idiv traps on MIN / -1; Java's answer is MIN, remainder 0.
    assert_eq!(binop(IDIV, i32::MIN, -1), int(i32::MIN));
    assert_eq!(binop(IREM, i32::MIN, -1), 0);
    assert_eq!(binop(IDIV, 5, -1), int(-5));
    assert_eq!(lbinop(LDIV, i64::MIN, -1), i64::MIN);
    assert_eq!(lbinop(LREM, i64::MIN, -1), 0);
    assert_eq!(lbinop(LDIV, 1 << 40, 3), (1 << 40) / 3);
}

#[test]
fn a_zero_divisor_goes_back_to_the_interpreter() {
    // iload_0 iload_1 idiv ireturn: stops at pc 2, depth 2, nothing
    // popped, so the interpreter can run idiv itself and throw.
    let (s, ctx, slots) = run(&[ILOAD_0, ILOAD_1, IDIV, IRETURN], &[7, 0], 2);
    assert_eq!((s, ctx.pc, ctx.depth), (BAIL, 2, 2));
    assert_eq!(&slots[2..4], &[7, 0]);
    let code = [LLOAD_0, LLOAD_2, LREM, LRETURN];
    let (s, ctx, _) = run(&code, &[7, 0, 0, 0], 4);
    assert_eq!((s, ctx.pc, ctx.depth), (BAIL, 2, 4));
}

#[test]
fn shifts_use_the_low_bits_of_the_count() {
    assert_eq!(binop(ISHL, 1, 33), 2); // 33 & 31 = 1
    assert_eq!(binop(ISHR, -16, 2), int(-4));
    assert_eq!(binop(IUSHR, -16, 28), 15);
    // lshl: a long, then an int count.
    let code = [LLOAD_0, ILOAD_2, LSHL, LRETURN];
    let (_, _, s) = run(&code, &[1, 0, 65], 3);
    assert_eq!(s[0], 2); // 65 & 63 = 1
    let code = [LLOAD_0, ILOAD_2, LUSHR, LRETURN];
    let (_, _, s) = run(&code, &[u64::MAX, 0, 60], 3);
    assert_eq!(s[0], 15);
}

#[test]
fn compares_give_minus_one_zero_one() {
    let code = [LLOAD_0, LLOAD_2, LCMP, IRETURN];
    let cmp = |a: i64, b: i64| run(&code, &[a as u64, 0, b as u64, 0], 4).2[0];
    assert_eq!(cmp(1, 2), int(-1));
    assert_eq!(cmp(2, 2), 0);
    assert_eq!(cmp(i64::MAX, i64::MIN), 1);
    let f = |op: u8, a: f32, b: f32| {
        let code = [FLOAD_0, FLOAD_1, op, IRETURN];
        let l = [u64::from(a.to_bits()), u64::from(b.to_bits())];
        run(&code, &l, 2).2[0]
    };
    assert_eq!(f(FCMPL, 1.0, 2.0), int(-1));
    assert_eq!(f(FCMPG, 2.0, 1.0), 1);
    assert_eq!(f(FCMPL, -0.0, 0.0), 0);
    assert_eq!(f(FCMPL, f32::NAN, 0.0), int(-1));
    assert_eq!(f(FCMPG, f32::NAN, 0.0), 1);
    let d = |op: u8, a: f64, b: f64| {
        let code = [DLOAD_0, DLOAD_2, op, IRETURN];
        let l = [a.to_bits(), 0, b.to_bits(), 0];
        run(&code, &l, 4).2[0]
    };
    assert_eq!(d(DCMPG, 0.5, f64::NAN), 1);
    assert_eq!(d(DCMPL, 0.5, f64::NAN), int(-1));
    assert_eq!(d(DCMPL, 3.0, 0.5), 1);
}

#[test]
fn floats_and_doubles() {
    let f = |op: u8, a: f32, b: f32| {
        let code = [FLOAD_0, FLOAD_1, op, FRETURN];
        let l = [u64::from(a.to_bits()), u64::from(b.to_bits())];
        let r = run(&code, &l, 2).2[0];
        assert_eq!(r >> 32, 0, "a float's slot is zero-extended");
        f32::from_bits(r as u32)
    };
    assert_eq!(f(FADD, 1.5, 2.25), 3.75);
    assert_eq!(f(FDIV, 1.0, 0.0), f32::INFINITY);
    assert_eq!(f(FREM, 7.5, 2.0), 1.5);
    assert_eq!(f(FREM, -7.5, 2.0), -1.5); // truncating, like fmod
    let d = |op: u8, a: f64, b: f64| {
        let code = [DLOAD_0, DLOAD_2, op, DRETURN];
        let r = run(&code, &[a.to_bits(), 0, b.to_bits(), 0], 4).2[0];
        f64::from_bits(r)
    };
    assert_eq!(d(DMUL, 1.5, -2.0), -3.0);
    assert_eq!(d(DSUB, 0.1, 0.2), 0.1 - 0.2);
    assert_eq!(d(DREM, 10.0, 3.0), 1.0);
    let neg = run(&[FLOAD_0, FNEG, FRETURN], &[u64::from(0f32.to_bits())], 1);
    assert_eq!(neg.2[0], u64::from((-0f32).to_bits()));
    let neg = run(&[DLOAD_0, DNEG, DRETURN], &[2f64.to_bits(), 0], 2);
    assert_eq!(f64::from_bits(neg.2[0]), -2.0);
}

#[test]
fn conversions_saturate_like_java() {
    let d2i = |x: f64| run(&[DLOAD_0, D2I, IRETURN], &[x.to_bits(), 0], 2).2[0];
    assert_eq!(d2i(3.99), 3);
    assert_eq!(d2i(-3.99), int(-3));
    assert_eq!(d2i(f64::NAN), 0);
    assert_eq!(d2i(1e20), int(i32::MAX));
    assert_eq!(d2i(-1e20), int(i32::MIN));
    let f2l = |x: f32| {
        run(&[FLOAD_0, F2L, LRETURN], &[u64::from(x.to_bits())], 2).2[0]
    };
    assert_eq!(f2l(f32::NAN), 0);
    assert_eq!(f2l(f32::INFINITY), i64::MAX as u64);
    assert_eq!(f2l(-2.5), -2i64 as u64);
    let i2b = |x: i32| run(&[ILOAD_0, I2B, IRETURN], &[int(x)], 1).2[0];
    assert_eq!(i2b(200), int(-56));
    let i2c = |x: i32| run(&[ILOAD_0, I2C, IRETURN], &[int(x)], 1).2[0];
    assert_eq!(i2c(-1), 65535);
    let i2s = |x: i32| run(&[ILOAD_0, I2S, IRETURN], &[int(x)], 1).2[0];
    assert_eq!(i2s(40000), int(-25536));
    let i2l = run(&[ILOAD_0, I2L, LRETURN], &[int(-5)], 2).2[0];
    assert_eq!(i2l, -5i64 as u64);
    let l2i = run(&[LLOAD_0, L2I, IRETURN], &[0x1_0000_0007, 0], 2).2[0];
    assert_eq!(l2i, 7);
    let i2d = run(&[ILOAD_0, I2D, DRETURN], &[int(-3)], 2).2[0];
    assert_eq!(f64::from_bits(i2d), -3.0);
    let l2f = run(&[LLOAD_0, L2F, FRETURN], &[1 << 40, 0], 2).2[0];
    assert_eq!(f32::from_bits(l2f as u32), (1u64 << 40) as f32);
    let d2f = run(&[DLOAD_0, D2F, FRETURN], &[0.1f64.to_bits(), 0], 2).2[0];
    assert_eq!(f32::from_bits(d2f as u32), 0.1f64 as f32);
}

#[test]
fn constants() {
    let one = |code: &[u8]| run(code, &[], 2).2[0];
    assert_eq!(one(&[ICONST_M1, IRETURN]), int(-1));
    assert_eq!(one(&[BIPUSH, 0x80, IRETURN]), int(-128));
    assert_eq!(one(&[SIPUSH, 0x7f, 0xff, IRETURN]), 32767);
    assert_eq!(one(&[LDC, 1, IRETURN]), 1_000_000);
    assert_eq!(one(&[LDC2_W, 0, 2, LRETURN]), (-1i64 << 40) as u64);
    assert_eq!(one(&[LDC, 4, FRETURN]), u64::from(1.5f32.to_bits()));
    assert_eq!(one(&[LDC2_W, 0, 5, DRETURN]), (-0.25f64).to_bits());
    assert_eq!(one(&[FCONST_2, FRETURN]), u64::from(2f32.to_bits()));
    assert_eq!(one(&[DCONST_1, DRETURN]), 1f64.to_bits());
    assert_eq!(one(&[LCONST_1, LRETURN]), 1);
    // A constant the Env does not know (a String) is the interpreter's.
    let (s, ctx, _) = run(&[LDC, 9, ARETURN], &[], 1);
    assert_eq!((s, ctx.pc, ctx.depth), (BAIL, 0, 0));
}

#[test]
fn a_loop_runs_compiled() {
    // static long sum(int n) { long s = 0; for (int i = 0; i < n; i++)
    // s += i; return s; }   javac's bytecode, locals n, s (2), i.
    let code = [
        LCONST_0, LSTORE_1, // 0: s = 0
        ICONST_0, ISTORE_3, // 2: i = 0
        ILOAD_3, ILOAD_0, IF_ICMPGE, 0, 14, // 4: if (i >= n) goto 20
        LLOAD_1, ILOAD_3, I2L, LADD, LSTORE_1, // 9: s += i
        IINC, 3, 1, // 14: i++
        GOTO, 0xff, 0xf3, // 17: goto 4
        LLOAD_1, LRETURN, // 20: return s
    ];
    let (s, _, slots) = run(&code, &[100_000, 0, 0, 0], 4);
    assert_eq!(s, DONE);
    assert_eq!(slots[0], 4_999_950_000);
}

#[test]
fn stack_shuffles_move_whole_slots() {
    // No locals: ireturn copies the top into slot 0, the stack's bottom.
    let code = [ICONST_1, ICONST_2, DUP_X1, IRETURN];
    let (_, _, s) = run(&code, &[], 3);
    assert_eq!(&s[0..3], &[2, 1, 2]);
    let code = [ICONST_1, ICONST_2, ICONST_3, DUP2_X1, IRETURN];
    let (_, _, s) = run(&code, &[], 5);
    assert_eq!(&s[0..5], &[3, 3, 1, 2, 3]); // [2 3 1 2 3], then 3
    let code = [ICONST_1, ICONST_2, SWAP, IRETURN];
    let (_, _, s) = run(&code, &[], 2);
    assert_eq!(&s[0..2], &[1, 1]); // [2 1], then 1
}

#[test]
fn switches_pick_their_targets() {
    // switch (x) { case 1: return 10; case 3: return 30; default: -1 }
    // as a tableswitch (low 1, high 3) at pc 1: pad to 4.
    let mut code = vec![ILOAD_0, TABLESWITCH, 0, 0];
    let entry = |v: i32| v.to_be_bytes();
    // default, low, high, offsets for 1, 2, 3 (relative to pc 1)
    for v in [31, 1, 3, 27, 31, 35] {
        code.extend(entry(v));
    }
    // pc 28: bipush 10 ireturn; 32: iconst_m1 ireturn ...
    code.extend([BIPUSH, 10, IRETURN, NOP]); // 28
    code.extend([ICONST_M1, IRETURN, NOP, NOP]); // 32
    code.extend([BIPUSH, 30, IRETURN]); // 36
    let f = |x: i32| run(&code, &[int(x)], 1).2[0];
    assert_eq!(f(1), 10);
    assert_eq!(f(2), int(-1));
    assert_eq!(f(3), 30);
    assert_eq!(f(4), int(-1));
    assert_eq!(f(i32::MIN), int(-1));
}

#[test]
fn methods_with_jsr_or_inconsistent_stacks_are_refused() {
    let m = Method {
        code: &[JSR, 0, 3, RETURN],
        max_locals: 0,
        max_stack: 1,
    };
    assert!(compile(&m, &mut NoPool).is_err());
    // Two paths reach pc 6 with depths 0 and 1.
    let m = Method {
        code: &[ILOAD_0, IFEQ, 0, 4, ICONST_1, NOP, RETURN],
        max_locals: 1,
        max_stack: 1,
    };
    assert!(compile(&m, &mut NoPool).is_err());
}

#[test]
fn no_native_stack_left_means_the_interpreter() {
    let m = Method {
        code: &[ICONST_1, IRETURN],
        max_locals: 0,
        max_stack: 1,
    };
    let c = compile(&m, &mut NoPool).unwrap();
    let mut ctx = Ctx {
        stack_limit: u64::MAX,
        ..ctx()
    };
    let s = run_in_test(&c.code, &mut ctx, &mut [0u64; 1]);
    assert_eq!((s, ctx.pc, ctx.depth), (BAIL, 0, 0));
}

#[test]
fn a_loop_polls_at_its_back_edge_and_its_return() {
    // static void f(int n) { while (n-- > 0); }: 0: iload_0; 1: iinc 0
    // -1; 4: ifle +6 (to 10); 7: goto -7 (to 0); 10: return.
    let code = [ILOAD_0, IINC, 0, 0xff, IFLE, 0, 6, GOTO, 0xff, 0xf9, RETURN];
    let m = Method {
        code: &code,
        max_locals: 1,
        max_stack: 1,
    };
    let c = compile(&m, &mut NoPool).unwrap();
    assert_eq!(c.polls, 2);
    // With the flag set, every poll calls the helper: 5 back edges and
    // the return.
    let set = AtomicU8::new(1);
    let mut ctx = Ctx {
        poll: set.as_ptr() as u64,
        ..Ctx::default()
    };
    let before = POLLS.load(Ordering::Relaxed);
    let s = run_in_test(&c.code, &mut ctx, &mut [5, 0]);
    assert_eq!(s, DONE);
    assert_eq!(POLLS.load(Ordering::Relaxed) - before, 6);
}

#[test]
fn a_reference_store_marks_the_card_of_its_object() {
    struct OneField;
    impl Env for OneField {
        fn call_slots(&self, _: u8, _: u16) -> Option<(usize, usize)> {
            None
        }
        fn field_slots(&self, _: u16) -> Option<usize> {
            Some(1)
        }
        fn constant(&self, _: u16) -> Option<Const> {
            None
        }
        fn field(&self, _: u8, _: u16) -> Option<Field> {
            Some(Field {
                offset: 8,
                kind: Kind::Ref,
                statics: None,
                volatile: true,
            })
        }
        fn boolean_array(&self) -> Option<u32> {
            None
        }
        fn helper(&mut self, _: usize, _: usize) -> Option<Helper> {
            None
        }
        fn safepoint(&self) -> usize {
            0
        }
    }
    // putfield #1 with the object at heap offset 1024 (card 2) and the
    // value 0x1234: aload_0, aload_1, putfield, return.
    let code = [ALOAD_0, ALOAD_1, PUTFIELD, 0, 1, RETURN];
    let m = Method {
        code: &code,
        max_locals: 2,
        max_stack: 2,
    };
    let c = compile(&m, &mut OneField).unwrap();
    let mut heap = vec![0u8; 2048];
    let mut cards = vec![0xffu8; 4];
    let mut ctx = Ctx {
        heap: heap.as_mut_ptr() as u64,
        cards: cards.as_mut_ptr() as u64,
        ..ctx()
    };
    let s = run_in_test(&c.code, &mut ctx, &mut [1024, 0x1234, 0, 0]);
    assert_eq!(s, DONE);
    assert_eq!(&heap[1032..1036], &0x1234u32.to_le_bytes());
    assert_eq!(cards, [0xff, 0xff, 0, 0xff]);
}

#[test]
fn a_poll_can_send_the_frame_to_the_interpreter() {
    // 99 nops, then a loop that the helper (pc >= 99) ends with BAIL.
    let mut code = vec![NOP; 99];
    code.extend([GOTO, 0, 0]); // 99: goto 99
    let m = Method {
        code: &code,
        max_locals: 0,
        max_stack: 0,
    };
    let c = compile(&m, &mut NoPool).unwrap();
    let set = AtomicU8::new(1);
    let mut ctx = Ctx {
        poll: set.as_ptr() as u64,
        ..Ctx::default()
    };
    let s = run_in_test(&c.code, &mut ctx, &mut []);
    assert_eq!((s, ctx.pc, ctx.depth), (BAIL, 99, 0));
}

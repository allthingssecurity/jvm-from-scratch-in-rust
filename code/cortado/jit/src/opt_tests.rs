//! The optimizing JIT, run without a VM: small methods in hand-written
//! bytecode, compiled through the whole pipeline and called with their
//! arguments in a slot array.
use crate::cache::run_in_test;
use crate::ir::{MethodId, Ty};
use crate::op::*;
use crate::opt::{
    CallReq, Constant, Helpers, Invoke, MethodInfo, OptEnv, Options, Target,
    compile_opt,
};
use crate::{Ctx, DONE, Field};

/// Static methods with no constant pool, by number; method 1 calls
/// method 0 through constant pool entry 7 (an invokestatic).
struct Methods(Vec<MethodInfo>);

impl OptEnv for Methods {
    fn method(&self, m: MethodId) -> MethodInfo {
        self.0[m].clone()
    }
    fn invoke(&mut self, _: MethodId, _: usize) -> Option<Invoke> {
        let callee = &self.0[0];
        Some(Invoke {
            args: callee.params.clone(),
            ret: callee.ret,
            target: Target::Static(0),
        })
    }
    fn field(&self, _: MethodId, _: usize) -> Option<Field> {
        None
    }
    fn constant(&self, _: MethodId, _: usize) -> Option<Constant> {
        None
    }
    fn class(&self, _: MethodId, _: usize) -> Option<u32> {
        None
    }
    fn boolean_array(&self) -> Option<u32> {
        None
    }
    fn call_site(&mut self, _: &CallReq) -> u64 {
        0
    }
    fn helpers(&self) -> Helpers {
        Helpers {
            deopt: deopt as *const () as usize,
            ..Helpers::default()
        }
    }
    fn code_id(&self) -> u32 {
        7
    }
    fn invalid_flag(&self) -> usize {
        &NEVER as *const u8 as usize
    }
}

static NEVER: u8 = 0;
static NO_POLL: u64 = 0;

/// The deopt helper of the tests: says where the code stopped.
extern "sysv64" fn deopt(
    ctx: *mut Ctx,
    at: u64,
    status: u64,
    saved: *const u64,
) -> u64 {
    let _ = (ctx, status, saved);
    0x1000 + (at & 0xffff)
}

fn method(
    code: &[u8],
    params: &[Ty],
    ret: Ty,
    max_locals: usize,
) -> MethodInfo {
    MethodInfo {
        name: "T.m".into(),
        code: code.to_vec(),
        max_locals,
        max_stack: 8,
        params: params.to_vec(),
        ret,
        is_static: true,
        inline: true,
    }
}

/// Compiles method `m` of `env` and runs it with `args` as its first
/// locals; returns the status and local 0.
fn run(env: &mut Methods, m: MethodId, args: &[u64]) -> (u64, u64) {
    let c = compile_opt(env, m, Options::default()).expect("compiles");
    let mut slots = args.to_vec();
    slots.resize(c.frame_slots + 4, 0xdead_beef);
    let mut ctx = Ctx {
        poll: &NO_POLL as *const u64 as u64,
        ..Ctx::default()
    };
    let s = run_in_test(&c.code, &mut ctx, &mut slots);
    (s, slots[0])
}

fn int(v: i32) -> u64 {
    u64::from(v as u32)
}

#[test]
fn a_loop_sums() {
    // int s = 0; for (int i = 0; i < n; i++) s += i; return s;
    let code = [
        ICONST_0, ISTORE_1, ICONST_0, ISTORE_2, // s = 0, i = 0
        ILOAD_2, ILOAD_0, IF_ICMPGE, 0, 13, // 4: if (i >= n) goto 17
        ILOAD_1, ILOAD_2, IADD, ISTORE_1, // s += i
        IINC, 2, 1, // i++
        GOTO, 0xff, 0xf4, // goto 4
        ILOAD_1, IRETURN, // 19
    ];
    let mut env = Methods(vec![method(&code, &[Ty::I], Ty::I, 3)]);
    assert_eq!(run(&mut env, 0, &[int(100)]), (DONE, int(4950)));
}

fn one(code: &[u8], params: &[Ty], ret: Ty, locals: usize) -> Methods {
    Methods(vec![method(code, params, ret, locals)])
}

#[test]
fn swapping_in_a_loop_is_a_cycle_of_moves() {
    // while (n > 0) { int t = a; a = b; b = t; n--; } return a * 10 + b;
    let code = [
        ILOAD_0, IFLE, 0, 15, // 0: if (n <= 0) goto 16
        ILOAD_1, ISTORE_3, ILOAD_2, ISTORE_1, ILOAD_3, ISTORE_2, IINC, 0,
        0xff, // n--
        GOTO, 0xff, 0xf3, // 13: goto 0
        ILOAD_1, BIPUSH, 10, IMUL, ILOAD_2, IADD, IRETURN,
    ];
    let mut env = one(&code, &[Ty::I, Ty::I, Ty::I], Ty::I, 4);
    assert_eq!(run(&mut env, 0, &[3, 1, 2]), (DONE, 21));
    assert_eq!(run(&mut env, 0, &[4, 1, 2]), (DONE, 12));
}

#[test]
fn division_follows_the_jvms() {
    let mut div =
        one(&[ILOAD_0, ILOAD_1, IDIV, IRETURN], &[Ty::I; 2], Ty::I, 2);
    let mut rem =
        one(&[ILOAD_0, ILOAD_1, IREM, IRETURN], &[Ty::I; 2], Ty::I, 2);
    let min = int(i32::MIN);
    assert_eq!(run(&mut div, 0, &[min, int(-1)]), (DONE, min));
    assert_eq!(run(&mut div, 0, &[int(7), int(-2)]), (DONE, int(-3)));
    assert_eq!(run(&mut rem, 0, &[min, int(-1)]), (DONE, 0));
    assert_eq!(run(&mut rem, 0, &[int(-7), int(2)]), (DONE, int(-1)));
    // A zero divisor leaves through the deopt helper (the test's says
    // 0x1000 + the site).
    let (s, _) = run(&mut div, 0, &[int(1), 0]);
    assert!(s >= 0x1000, "{s:#x}");
}

#[test]
fn shifts_and_long_compares() {
    let mut shl =
        one(&[ILOAD_0, ILOAD_1, ISHL, IRETURN], &[Ty::I; 2], Ty::I, 2);
    assert_eq!(run(&mut shl, 0, &[1, 33]), (DONE, 2));
    let code = [LLOAD_0, ILOAD_2, LSHL, LRETURN];
    let mut lshl = one(&code, &[Ty::J, Ty::I], Ty::J, 3);
    assert_eq!(run(&mut lshl, 0, &[1, 0, 65]), (DONE, 2));
    let code = [LLOAD_0, LLOAD_2, LCMP, IRETURN];
    let mut lcmp = one(&code, &[Ty::J, Ty::J], Ty::I, 4);
    assert_eq!(run(&mut lcmp, 0, &[1 << 40, 0, 5, 0]), (DONE, 1));
    assert_eq!(run(&mut lcmp, 0, &[u64::MAX, 0, 0, 0]), (DONE, int(-1)));
    assert_eq!(run(&mut lcmp, 0, &[9, 0, 9, 0]), (DONE, 0));
}

#[test]
fn float_conversions_saturate() {
    let mut f2i = one(&[FLOAD_0, F2I, IRETURN], &[Ty::F], Ty::I, 1);
    let f = |x: f32| u64::from(x.to_bits());
    assert_eq!(run(&mut f2i, 0, &[f(f32::NAN)]), (DONE, 0));
    assert_eq!(run(&mut f2i, 0, &[f(f32::INFINITY)]), (DONE, int(i32::MAX)));
    assert_eq!(run(&mut f2i, 0, &[f(-1e20)]), (DONE, int(i32::MIN)));
    assert_eq!(run(&mut f2i, 0, &[f(-3.7)]), (DONE, int(-3)));
    let mut d2l = one(&[DLOAD_0, D2L, LRETURN], &[Ty::D], Ty::J, 2);
    let d = |x: f64| x.to_bits();
    assert_eq!(run(&mut d2l, 0, &[d(f64::NAN), 0]), (DONE, 0));
    assert_eq!(run(&mut d2l, 0, &[d(1e30), 0]), (DONE, i64::MAX as u64));
    assert_eq!(run(&mut d2l, 0, &[d(-2.5), 0]), (DONE, -2i64 as u64));
}

#[test]
fn nan_compares_as_fcmpl_and_fcmpg_say() {
    let f = |x: f32| u64::from(x.to_bits());
    let mut l = one(&[FLOAD_0, FLOAD_1, FCMPL, IRETURN], &[Ty::F; 2], Ty::I, 2);
    let mut g = one(&[FLOAD_0, FLOAD_1, FCMPG, IRETURN], &[Ty::F; 2], Ty::I, 2);
    let nan = [f(f32::NAN), f(1.0)];
    assert_eq!(run(&mut l, 0, &nan), (DONE, int(-1)));
    assert_eq!(run(&mut g, 0, &nan), (DONE, 1));
    assert_eq!(run(&mut l, 0, &[f(2.0), f(1.0)]), (DONE, 1));
    assert_eq!(run(&mut g, 0, &[f(1.0), f(1.0)]), (DONE, 0));
}

#[test]
fn a_small_static_method_is_inlined() {
    let sq = method(&[ILOAD_0, ILOAD_0, IMUL, IRETURN], &[Ty::I], Ty::I, 1);
    // f(a) = sq(a) + sq(a + 1)
    let f = method(
        &[
            ILOAD_0,
            INVOKESTATIC,
            0,
            7,
            ILOAD_0,
            ICONST_1,
            IADD,
            INVOKESTATIC,
            0,
            7,
            IADD,
            IRETURN,
        ],
        &[Ty::I],
        Ty::I,
        1,
    );
    let mut env = Methods(vec![sq, f]);
    assert_eq!(run(&mut env, 1, &[int(3)]), (DONE, int(25)));
    let c = compile_opt(&mut env, 1, Options::default()).unwrap();
    assert_eq!(c.notes.len(), 2);
    assert!(c.notes[0].contains("inlined"), "{:?}", c.notes);
    // Not inlined, it would need a call helper (0 here).
    let o = Options {
        max_inline_size: 0,
        ..Options::default()
    };
    let c = compile_opt(&mut env, 1, o).unwrap();
    assert!(c.notes[0].contains("too big"), "{:?}", c.notes);
}

#[test]
fn more_live_values_than_registers_spill() {
    // Locals 1..=12 = x + k, all live at once, then summed.
    let mut code = Vec::new();
    for k in 1..=12u8 {
        code.extend_from_slice(&[ILOAD_0, BIPUSH, k, IADD, ISTORE, k]);
    }
    code.extend_from_slice(&[ILOAD, 1]);
    for k in 2..=12u8 {
        code.extend_from_slice(&[ILOAD, k, IADD]);
    }
    code.push(IRETURN);
    let mut env = one(&code, &[Ty::I], Ty::I, 13);
    let c = compile_opt(&mut env, 0, Options::default()).unwrap();
    assert!(c.spill_slots > 0);
    assert_eq!(run(&mut env, 0, &[int(5)]), (DONE, int(12 * 5 + 78)));
}

#[test]
fn doubles_in_a_loop() {
    // double s = 0; for (int i = 1; i <= n; i++) s += 1.0 / i;
    let code = [
        DCONST_0, DSTORE_1, ICONST_1, ISTORE_3, // 0
        ILOAD_3, ILOAD_0, IF_ICMPGT, 0, 16, // 4: if (i > n) goto 22
        DLOAD_1, DCONST_1, ILOAD_3, I2D, DDIV, DADD, DSTORE_1, IINC, 3, 1,
        GOTO, 0xff, 0xf1, // 19: goto 4
        DLOAD_1, DRETURN, // 22
    ];
    let mut env = one(&code, &[Ty::I], Ty::D, 4);
    let want = 0.0 + 1.0 / 1.0 + 1.0 / 2.0 + 1.0 / 3.0 + 1.0 / 4.0;
    assert_eq!(run(&mut env, 0, &[int(4)]), (DONE, f64::to_bits(want)));
}

#[test]
fn the_ir_has_phis_at_the_loop() {
    let code = [
        ICONST_0, ISTORE_1, ICONST_0, ISTORE_2, ILOAD_2, ILOAD_0, IF_ICMPGE, 0,
        13, ILOAD_1, ILOAD_2, IADD, ISTORE_1, IINC, 2, 1, GOTO, 0xff, 0xf4,
        ILOAD_1, IRETURN,
    ];
    let mut env = one(&code, &[Ty::I], Ty::I, 3);
    let f = crate::opt::build_only(&mut env, 0, Options::default()).unwrap();
    let text = f.print();
    assert!(text.contains("(loop)"), "{text}");
    assert_eq!(text.matches("phi(").count(), 2, "{text}");
    assert!(text.contains("safepoint poll"), "{text}");
}

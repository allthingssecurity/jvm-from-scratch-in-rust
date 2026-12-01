//! The template JIT inside the VM (chapter 16): every method compiled at
//! its first call (`vm.call` itself starts in the interpreter), and the
//! answers, the exceptions and their stacks the same as interpreted.
use super::*;
use crate::JitOptions;

fn jit(vm: &mut Vm) {
    vm.set_jit(Some(JitOptions {
        threshold: 0,
        sync: true,
        ..JitOptions::default()
    }));
}

#[test]
fn recursion_runs_compiled() {
    let mut a = Asm::new();
    let fib = a.methodref("fib", "(I)I");
    let f = fib as u8;
    let code = [
        0x1a, 0x05, 0xa2, 0, 5, 0x1a, 0xac, 0x1a, 0x04, 0x64, 0xb8, 0, f, 0x1a,
        0x05, 0x64, 0xb8, 0, f, 0x60, 0xac,
    ];
    a.static_method("fib", "(I)I", 3, 1, &code);
    let mut vm = a.vm("jit-fib");
    jit(&mut vm);
    assert_eq!(int(vm.call("T", "fib", "(I)I", &[20])), 6765);
    assert_eq!(vm.jit_counts(), (1, 0));
}

#[test]
fn an_exception_in_compiled_code_has_the_same_stack() {
    let mut a = Asm::new();
    let f = a.methodref("f", "()I");
    let g = a.methodref("g", "()I");
    // h calls g calls f, which divides 1 by 0 at pc 2: f and g run
    // compiled, and f stops at idiv for the interpreter to throw.
    a.static_method("f", "()I", 2, 0, &[0x04, 0x03, 0x6c, 0xac]);
    a.static_method("g", "()I", 1, 0, &[0xb8, 0, f as u8, 0xac]);
    a.static_method("h", "()I", 1, 0, &[0xb8, 0, g as u8, 0xac]);
    let mut vm = a.vm("jit-div0");
    jit(&mut vm);
    let e = vm.call("T", "h", "()I", &[]).unwrap_err();
    assert_eq!(
        trace(&vm, e),
        "java.lang.ArithmeticException: / by zero\n\
         \tat T.f(Unknown Source)\n\tat T.g(Unknown Source)\n\
         \tat T.h(Unknown Source)\n"
    );
    assert_eq!(vm.jit_counts().0, 2);
}

#[test]
fn a_compiled_caller_catches_what_its_callee_throws() {
    let mut a = Asm::new();
    let f = a.methodref("f", "()I");
    let g = a.methodref("g", "()I");
    a.static_method("f", "()I", 2, 0, &[0x04, 0x03, 0x6c, 0xac]);
    // g: 0: invokestatic f; 3: ireturn; 4: pop; 5: bipush 7; 7: ireturn,
    // with a handler for anything thrown in 0..3. g runs compiled until
    // f throws; the interpreter finds the handler and runs it.
    let code = [0xb8, 0, f as u8, 0xac, 0x57, 0x10, 7, 0xac];
    a.method_with(STATIC, "g", "()I", Some((1, 0, &code)), &[[0, 3, 4, 0]]);
    a.static_method("h", "()I", 1, 0, &[0xb8, 0, g as u8, 0xac]);
    let mut vm = a.vm("jit-catch");
    jit(&mut vm);
    assert_eq!(int(vm.call("T", "h", "()I", &[])), 7);
}

#[test]
fn compiled_recursion_overflows_where_the_interpreter_does() {
    let mut a = Asm::new();
    let f = a.methodref("f", "()V");
    // static void f() { f(); }: compiled frames nest on the native stack
    // until its limit, then the rest run interpreted.
    a.static_method("f", "()V", 0, 0, &[0xb8, 0, f as u8, 0xb1]);
    let mut vm = a.vm("jit-frames");
    jit(&mut vm);
    let e = vm.call("T", "f", "()V", &[]).unwrap_err();
    let want = Kind::Exception("java.lang.StackOverflowError", "".into());
    assert_eq!(e.kind, want);
    assert_eq!(e.depth, 1 << 20);
    assert!(vm.jit_counts().1 > 0, "the native stack limit was reached");
}

// Chapter 17: the same programs with the optimizing JIT at the first
// call, small methods inlined.

fn opt(vm: &mut Vm) {
    vm.set_jit(Some(JitOptions {
        threshold: 0,
        sync: true,
        opt: true,
        opt_threshold: Some(0),
        ..JitOptions::default()
    }));
}

fn opt_counts(vm: &Vm) -> (usize, u64) {
    use std::sync::atomic::Ordering::Relaxed;
    (vm.opt.compiled.load(Relaxed), vm.opt.deopts.load(Relaxed))
}

#[test]
fn optimized_recursion_runs() {
    let mut a = Asm::new();
    let fib = a.methodref("fib", "(I)I");
    let f = fib as u8;
    let code = [
        0x1a, 0x05, 0xa2, 0, 5, 0x1a, 0xac, 0x1a, 0x04, 0x64, 0xb8, 0, f, 0x1a,
        0x05, 0x64, 0xb8, 0, f, 0x60, 0xac,
    ];
    a.static_method("fib", "(I)I", 3, 1, &code);
    let mut vm = a.vm("opt-fib");
    opt(&mut vm);
    assert_eq!(int(vm.call("T", "fib", "(I)I", &[20])), 6765);
    assert_eq!(opt_counts(&vm).0, 1);
}

#[test]
fn deoptimizing_rebuilds_the_inlined_frames() {
    let mut a = Asm::new();
    let f = a.methodref("f", "()I");
    let g = a.methodref("g", "()I");
    // h runs interpreted (vm.call starts there) and calls g, compiled
    // with f inlined: one compiled frame for two methods. f's division
    // by zero leaves it, deoptimization rebuilds both interpreter
    // frames, and the stack trace is the interpreter's.
    a.static_method("f", "()I", 2, 0, &[0x04, 0x03, 0x6c, 0xac]);
    a.static_method("g", "()I", 1, 0, &[0xb8, 0, f as u8, 0xac]);
    a.static_method("h", "()I", 1, 0, &[0xb8, 0, g as u8, 0xac]);
    let mut vm = a.vm("opt-div0");
    // Resolved first, by the interpreter: inlining needs resolved calls.
    let _ = vm.call("T", "h", "()I", &[]);
    opt(&mut vm);
    let e = vm.call("T", "h", "()I", &[]).unwrap_err();
    assert_eq!(
        trace(&vm, e),
        "java.lang.ArithmeticException: / by zero\n\
         \tat T.f(Unknown Source)\n\tat T.g(Unknown Source)\n\
         \tat T.h(Unknown Source)\n"
    );
    assert_eq!(opt_counts(&vm).1, 1);
}

#[test]
fn an_optimized_caller_catches_what_its_callee_throws() {
    let mut a = Asm::new();
    let f = a.methodref("f", "()I");
    let g = a.methodref("g", "()I");
    a.static_method("f", "()I", 2, 0, &[0x04, 0x03, 0x6c, 0xac]);
    let code = [0xb8, 0, f as u8, 0xac, 0x57, 0x10, 7, 0xac];
    a.method_with(STATIC, "g", "()I", Some((1, 0, &code)), &[[0, 3, 4, 0]]);
    a.static_method("h", "()I", 1, 0, &[0xb8, 0, g as u8, 0xac]);
    let mut vm = a.vm("opt-catch");
    let _ = vm.call("T", "h", "()I", &[]);
    opt(&mut vm);
    assert_eq!(int(vm.call("T", "h", "()I", &[])), 7);
}

#[test]
fn optimized_recursion_overflows_too() {
    let mut a = Asm::new();
    let f = a.methodref("f", "()V");
    a.static_method("f", "()V", 0, 0, &[0xb8, 0, f as u8, 0xb1]);
    let mut vm = a.vm("opt-frames");
    let _ = vm.call("T", "f", "()V", &[]);
    opt(&mut vm);
    // f inlines itself once (MaxRecursiveInlineLevel), so a compiled
    // frame record stands for two Java frames: the error comes when the
    // records run out, deeper in Java frames than in the interpreter, as
    // HotSpot's compiled frames also reach deeper than its interpreted
    // ones. The JVMS leaves the depth to the implementation (2.5.2).
    let e = vm.call("T", "f", "()V", &[]).unwrap_err();
    let want = Kind::Exception("java.lang.StackOverflowError", "".into());
    assert_eq!(e.kind, want);
    assert!(e.depth >= 1 << 20, "{}", e.depth);
    assert!(opt_counts(&vm).0 > 0);
}

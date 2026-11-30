//! Interpreter tests on class files assembled by hand, so they need no
//! JDK: a class `T` whose static methods hold the bytecode under test.
//! The Java programs compared with HotSpot are in code/ch04-interpreter.
use crate::{Abort, ClassId, ClassPath, Kind, Trace, Vm};
use std::path::PathBuf;

/// A tiny class file assembler: a constant pool and methods.
struct Asm {
    name: String,
    access: u16,
    pool: Vec<Vec<u8>>,
    methods: Vec<Vec<u8>>,
    /// Pool indexes of the Class entries of the superinterfaces.
    interfaces: Vec<u16>,
}

const PUBLIC: u16 = 0x0001;
const STATIC: u16 = 0x0008;
const NATIVE: u16 = 0x0100;
const INTERFACE: u16 = 0x0200;
const ABSTRACT: u16 = 0x0400;

fn u2(v: u16) -> [u8; 2] {
    v.to_be_bytes()
}

impl Asm {
    fn new() -> Asm {
        Asm::class(0x0021, "T", "java/lang/Object", &[])
    }

    /// A class or interface with this access, name, superclass and
    /// superinterfaces, and no methods yet.
    fn class(access: u16, name: &str, sup: &str, interfaces: &[&str]) -> Asm {
        let mut a = Asm {
            name: name.to_string(),
            access,
            pool: Vec::new(),
            methods: Vec::new(),
            interfaces: Vec::new(),
        };
        a.utf8(name); // #1
        a.entry(&[7, 0, 1]); // #2 Class (this class)
        a.utf8(sup); // #3
        a.entry(&[7, 0, 3]); // #4 Class (superclass)
        a.utf8("Code"); // #5
        for i in interfaces {
            let n = a.utf8(i);
            let c = a.entry(&[7, (n >> 8) as u8, n as u8]);
            a.interfaces.push(c);
        }
        a
    }

    /// An instance method returning the int constant `v` (-1 to 5), or
    /// an abstract one if `v` is None.
    fn returns(&mut self, access: u16, name: &str, v: Option<i32>) {
        match v {
            Some(v) => {
                let code = [0x03 + v as u8, 0xac]; // iconst_<v>; ireturn
                self.method(access, name, "()I", Some((1, 1, &code)));
            }
            None => self.method(access | ABSTRACT, name, "()I", None),
        }
    }

    fn entry(&mut self, bytes: &[u8]) -> u16 {
        self.pool.push(bytes.to_vec());
        self.pool.len() as u16
    }

    fn utf8(&mut self, s: &str) -> u16 {
        let mut e = vec![1];
        e.extend(u2(s.len() as u16));
        e.extend(s.as_bytes());
        self.entry(&e)
    }

    /// A Methodref to T.name desc.
    fn methodref(&mut self, name: &str, desc: &str) -> u16 {
        let (n, d) = (self.utf8(name), self.utf8(desc));
        let nat =
            self.entry(&[12, (n >> 8) as u8, n as u8, (d >> 8) as u8, d as u8]);
        self.entry(&[10, 0, 2, (nat >> 8) as u8, nat as u8])
    }

    fn method(
        &mut self,
        access: u16,
        name: &str,
        desc: &str,
        code: Option<(u16, u16, &[u8])>,
    ) {
        self.method_with(access, name, desc, code, &[]);
    }

    /// A method with an exception table: (start, end, handler, catch).
    fn method_with(
        &mut self,
        access: u16,
        name: &str,
        desc: &str,
        code: Option<(u16, u16, &[u8])>,
        handlers: &[[u16; 4]],
    ) {
        let (n, d) = (self.utf8(name), self.utf8(desc));
        let mut m = Vec::new();
        m.extend(u2(access));
        m.extend(u2(n));
        m.extend(u2(d));
        match code {
            None => m.extend(u2(0)),
            Some((max_stack, max_locals, code)) => {
                m.extend(u2(1));
                m.extend(u2(5)); // "Code"
                let table = 8 * handlers.len() as u32;
                m.extend((12 + code.len() as u32 + table).to_be_bytes());
                m.extend(u2(max_stack));
                m.extend(u2(max_locals));
                m.extend((code.len() as u32).to_be_bytes());
                m.extend(code);
                m.extend(u2(handlers.len() as u16));
                for h in handlers {
                    h.iter().for_each(|&x| m.extend(u2(x)));
                }
                m.extend(u2(0)); // no attributes
            }
        }
        self.methods.push(m);
    }

    fn static_method(
        &mut self,
        name: &str,
        desc: &str,
        stack: u16,
        locals: u16,
        code: &[u8],
    ) {
        self.method(STATIC, name, desc, Some((stack, locals, code)));
    }

    fn bytes(&self) -> Vec<u8> {
        let mut b = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 65];
        b.extend(u2(self.pool.len() as u16 + 1));
        for e in &self.pool {
            b.extend(e);
        }
        b.extend(u2(self.access));
        b.extend(u2(2)); // this_class
        b.extend(u2(4)); // super_class
        b.extend(u2(self.interfaces.len() as u16));
        for &i in &self.interfaces {
            b.extend(u2(i));
        }
        b.extend(u2(0)); // fields
        b.extend(u2(self.methods.len() as u16));
        for m in &self.methods {
            b.extend(m);
        }
        b.extend(u2(0)); // attributes
        b
    }

    /// Writes T.class to a directory of its own and returns a VM that
    /// loads from there.
    fn vm(&self, test: &str) -> Vm {
        vm_of(&[self], test)
    }
}

/// Writes the classes to a directory of their own and returns a VM that
/// loads from there.
fn vm_of(classes: &[&Asm], test: &str) -> Vm {
    let dir: PathBuf = std::env::temp_dir()
        .join(format!("cortado-{test}-{}", std::process::id()));
    for c in classes {
        let file = dir.join(format!("{}.class", c.name));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, c.bytes()).unwrap();
    }
    let cp = ClassPath::parse(dir.to_str().unwrap());
    Vm::new(cp, Trace::default(), 1 << 20)
}

fn int(v: Result<u64, Abort>) -> i32 {
    v.unwrap() as i32
}

#[test]
fn arithmetic() {
    let mut a = Asm::new();
    // (7 - 2) * 3
    a.static_method("f", "()I", 2, 0, &[0x10, 7, 0x05, 0x64, 0x06, 0x68, 0xac]);
    let mut vm = a.vm("arith");
    assert_eq!(int(vm.call("T", "f", "()I", &[])), 15);
}

#[test]
fn division_by_zero_stops_with_the_stack() {
    let mut a = Asm::new();
    let f = a.methodref("f", "()I");
    // g calls f, which divides 1 by 0 at pc 2.
    a.static_method("f", "()I", 2, 0, &[0x04, 0x03, 0x6c, 0xac]);
    a.static_method("g", "()I", 1, 0, &[0xb8, 0, f as u8, 0xac]);
    let mut vm = a.vm("div0");
    let e = vm.call("T", "g", "()I", &[]).unwrap_err();
    let want =
        Kind::Exception("java.lang.ArithmeticException", "/ by zero".into());
    assert_eq!(e.kind, want);
    assert_eq!(e.stack, ["T.f(pc 2)", "T.g(pc 0)"]);
}

#[test]
fn longs_take_two_slots() {
    let mut a = Asm::new();
    // static long f(long a, int b) { long c = a + b; return c; }
    // a in locals 0-1, b in 2, c in 3-4.
    let code = [0x1e, 0x1c, 0x85, 0x61, 0x42, 0x21, 0xad];
    a.static_method("f", "(JI)J", 4, 5, &code);
    let mut vm = a.vm("long");
    let r = vm.call("T", "f", "(JI)J", &[1 << 40, 0, 5]).unwrap();
    assert_eq!(r as i64, (1 << 40) + 5);
}

#[test]
fn tableswitch() {
    let mut a = Asm::new();
    // iload_0; tableswitch at pc 1, padded to 4: default, low -1, high 1
    let mut code = vec![0x1a, 0xaa, 0, 0];
    for x in [36, -1, 1, 27, 30, 33] {
        code.extend(i32::to_be_bytes(x));
    }
    // pc 28: 10, pc 31: 20, pc 34: 30, pc 37: 0
    code.extend([0x10, 10, 0xac, 0x10, 20, 0xac, 0x10, 30, 0xac, 0x03, 0xac]);
    a.static_method("g", "(I)I", 1, 1, &code);
    let mut vm = a.vm("table");
    let mut g = |k: i32| int(vm.call("T", "g", "(I)I", &[k as u32 as u64]));
    assert_eq!([g(-1), g(0), g(1), g(2), g(i32::MIN)], [10, 20, 30, 0, 0]);
}

#[test]
fn lookupswitch() {
    let mut a = Asm::new();
    // iload_0; lookupswitch at pc 1: default, 3 pairs, sorted keys
    let mut code = vec![0x1a, 0xab, 0, 0];
    for x in [44, 3, -100, 35, 7, 38, 1_000_000, 41] {
        code.extend(i32::to_be_bytes(x));
    }
    // pc 36: 1, pc 39: 2, pc 42: 3, pc 45: 0
    code.extend([0x04, 0xac, 0, 0x05, 0xac, 0, 0x06, 0xac, 0, 0x03, 0xac]);
    a.static_method("g", "(I)I", 1, 1, &code);
    let mut vm = a.vm("lookup");
    let mut g = |k: i32| int(vm.call("T", "g", "(I)I", &[k as u32 as u64]));
    assert_eq!([g(-100), g(7), g(1_000_000), g(8)], [1, 2, 3, 0]);
}

#[test]
fn recursion_through_invokestatic() {
    let mut a = Asm::new();
    let fib = a.methodref("fib", "(I)I");
    let f = fib as u8;
    // javac's code for: if (n < 2) return n; return fib(n-1) + fib(n-2);
    let code = [
        0x1a, 0x05, 0xa2, 0, 5, 0x1a, 0xac, 0x1a, 0x04, 0x64, 0xb8, 0, f, 0x1a,
        0x05, 0x64, 0xb8, 0, f, 0x60, 0xac,
    ];
    a.static_method("fib", "(I)I", 3, 1, &code);
    let mut vm = a.vm("fib");
    assert_eq!(int(vm.call("T", "fib", "(I)I", &[20])), 6765);
}

#[test]
fn wide_locals_and_iinc() {
    let mut a = Asm::new();
    // int x (local 300) = 0; x += -1000 (wide iinc); return x;
    let code = [
        0x03, 0xc4, 0x36, 1, 44, 0xc4, 0x84, 1, 44, 0xfc, 0x18, 0xc4, 0x15, 1,
        44, 0xac,
    ];
    a.static_method("f", "()I", 1, 301, &code);
    let mut vm = a.vm("wide");
    assert_eq!(int(vm.call("T", "f", "()I", &[])), -1000);
}

#[test]
fn what_is_missing_names_its_chapter() {
    let mut a = Asm::new();
    a.static_method("f", "()V", 1, 0, &[0x01, 0xc2]); // monitorenter null
    let mut vm = a.vm("missing");
    let e = vm.call("T", "f", "()V", &[]).unwrap_err();
    assert_eq!(e.kind, Kind::Unsupported("monitorenter".into(), 15));
}

#[test]
fn a_native_with_no_implementation() {
    let mut a = Asm::new();
    let nope = a.methodref("nope", "()V");
    a.method(STATIC | NATIVE, "nope", "()V", None);
    a.static_method("f", "()V", 0, 0, &[0xb8, 0, nope as u8, 0xb1]);
    let mut vm = a.vm("native");
    let e = vm.call("T", "f", "()V", &[]).unwrap_err();
    assert_eq!(
        e.to_string(),
        "java.lang.UnsatisfiedLinkError: 'void T.nope()'\n\tat T.f(pc 0)"
    );
}

#[test]
fn boolean_arrays_keep_one_bit() {
    let mut a = Asm::new();
    // boolean[] z = new boolean[2]; z[1] = 3 (bastore keeps 3 & 1);
    // return z[1] + z.length;
    let code = [
        0x05, 0xbc, 4, 0x4b, 0x2a, 0x04, 0x06, 0x54, 0x2a, 0x04, 0x33, 0x2a,
        0xbe, 0x60, 0xac,
    ];
    a.static_method("f", "()I", 3, 1, &code);
    let mut vm = a.vm("bool");
    assert_eq!(int(vm.call("T", "f", "()I", &[])), 3);
}

#[test]
fn array_bounds_and_sizes() {
    let mut a = Asm::new();
    // int[] x = new int[2]; return x[2];
    a.static_method(
        "f",
        "()I",
        2,
        1,
        &[0x05, 0xbc, 10, 0x4b, 0x2a, 0x05, 0x2e, 0xac],
    );
    // new long[-1]
    a.static_method("g", "()V", 1, 0, &[0x02, 0xbc, 11, 0x57, 0xb1]);
    let mut vm = a.vm("bounds");
    let e = vm.call("T", "f", "()I", &[]).unwrap_err();
    let m = "Index 2 out of bounds for length 2".to_string();
    let want = Kind::Exception("java.lang.ArrayIndexOutOfBoundsException", m);
    assert_eq!(e.kind, want);
    let e = vm.call("T", "g", "()V", &[]).unwrap_err();
    let want =
        Kind::Exception("java.lang.NegativeArraySizeException", "-1".into());
    assert_eq!(e.kind, want);
}

#[test]
fn a_full_heap_is_out_of_memory() {
    let mut a = Asm::new();
    // loop: new byte[1000]; pop; goto loop
    a.static_method(
        "f",
        "()V",
        1,
        0,
        &[0x11, 0x03, 0xe8, 0xbc, 8, 0x57, 0xa7, 0xff, 0xfa],
    );
    let mut vm = a.vm("oom");
    let e = vm.call("T", "f", "()V", &[]).unwrap_err();
    let want =
        Kind::Exception("java.lang.OutOfMemoryError", "Java heap space".into());
    assert_eq!(e.kind, want);
}

/// The vtable of a class as "Class.method" strings.
fn vtable(vm: &mut Vm, name: &str) -> Vec<String> {
    let id = vm.load(name).unwrap();
    let c = vm.class(id);
    c.vtable
        .iter()
        .map(|m| match &m.conflict {
            Some(msg) => msg.clone(),
            None => format!("{}.{}", m.class_name, m.name),
        })
        .collect()
}

#[test]
fn a_subclass_keeps_the_vtable_indexes() {
    let mut a = Asm::class(0x21, "A", "java/lang/Object", &[]);
    a.returns(PUBLIC, "m", Some(1));
    a.returns(PUBLIC, "n", Some(2));
    let mut b = Asm::class(0x21, "B", "A", &[]);
    b.returns(PUBLIC, "k", Some(3));
    b.returns(PUBLIC, "n", Some(4));
    let mut vm = vm_of(&[&a, &b], "vtable");
    assert_eq!(vtable(&mut vm, "A"), ["A.m", "A.n"]);
    assert_eq!(vtable(&mut vm, "B"), ["A.m", "B.n", "B.k"]);
}

#[test]
fn package_access_is_overridden_only_in_the_package() {
    let mut a = Asm::class(0x21, "p/A", "java/lang/Object", &[]);
    a.returns(0, "m", Some(1));
    let mut b = Asm::class(0x21, "q/B", "p/A", &[]);
    b.returns(0, "m", Some(2));
    let mut c = Asm::class(0x21, "p/C", "q/B", &[]);
    c.returns(0, "m", Some(3));
    let mut vm = vm_of(&[&a, &b, &c], "package");
    // q/B.m overrides nothing; p/C.m overrides p/A.m only.
    assert_eq!(vtable(&mut vm, "q/B"), ["p/A.m", "q/B.m"]);
    assert_eq!(vtable(&mut vm, "p/C"), ["p/C.m", "q/B.m"]);
}

#[test]
fn defaults_the_most_specific_and_conflicts() {
    let iface = PUBLIC | INTERFACE | ABSTRACT;
    let mut l = Asm::class(iface, "L", "java/lang/Object", &[]);
    l.returns(PUBLIC, "side", Some(1));
    let mut r = Asm::class(iface, "R", "java/lang/Object", &[]);
    r.returns(PUBLIC, "side", Some(2));
    let mut s = Asm::class(iface, "S", "java/lang/Object", &["L"]);
    s.returns(PUBLIC, "side", Some(3));
    let mut x = Asm::class(iface, "X", "java/lang/Object", &[]);
    x.returns(PUBLIC, "x", None);
    let both = Asm::class(0x21, "Both", "java/lang/Object", &["L", "R"]);
    let sub = Asm::class(0x21, "Sub", "java/lang/Object", &["L", "S"]);
    let abs = Asm::class(0x421, "Abs", "java/lang/Object", &["X"]);
    let mut vm = vm_of(&[&l, &r, &s, &x, &both, &sub, &abs], "defaults");
    let conflict = "Conflicting default methods: L.side R.side";
    assert_eq!(vtable(&mut vm, "Both"), [conflict]);
    // S extends L, so S.side is the one maximally specific method.
    assert_eq!(vtable(&mut vm, "Sub"), ["S.side"]);
    // An abstract class gets an entry for the method it does not have.
    assert_eq!(vtable(&mut vm, "Abs"), ["X.x"]);
    let id = vm.load("Sub").unwrap();
    let itable = &vm.class(id).itable;
    let names: Vec<&str> = itable
        .iter()
        .map(|t| vm.class(t.interface).name.as_str())
        .collect();
    assert_eq!(names, ["L", "S"]);
    assert!(itable.iter().all(|t| &*t.methods[0].class_name == "S"));
}

#[test]
fn subtypes_of_classes_interfaces_and_arrays() {
    let iface = PUBLIC | INTERFACE | ABSTRACT;
    let i = Asm::class(iface, "I", "java/lang/Object", &[]);
    let j = Asm::class(iface, "J", "java/lang/Object", &["I"]);
    let a = Asm::class(0x21, "A", "java/lang/Object", &["J"]);
    let b = Asm::class(0x21, "B", "A", &[]);
    // A stand-in for the JDK's interface: arrays implement it (JLS 4.10.3).
    let cl = Asm::class(iface, "java/lang/Cloneable", "java/lang/Object", &[]);
    let mut vm = vm_of(&[&i, &j, &a, &b, &cl], "subtypes");
    let mut id = |n: &str| -> ClassId { vm.load(n).unwrap() };
    let names = [
        "I",
        "J",
        "A",
        "B",
        "[LB;",
        "[LI;",
        "[[LA;",
        "[Ljava/lang/Object;",
        "[[I",
        "[I",
        "[J",
        "java/lang/Cloneable",
    ];
    let ids: Vec<ClassId> = names.iter().map(|n| id(n)).collect();
    let is = |s: usize, t: usize| vm.is_subtype(ids[s], Some(ids[t]));
    assert!(is(3, 2) && is(3, 1) && is(3, 0) && is(1, 0)); // B A J I
    assert!(!is(2, 3) && !is(0, 1));
    assert!(is(4, 5) && !is(5, 4)); // B[] is an I[]
    assert!(is(6, 7) && is(8, 7) && !is(9, 7)); // A[][], int[][]: Object[]
    assert!(!is(9, 10) && !is(10, 9)); // int[] and long[]
    assert!(is(9, 11) && is(4, 11) && !is(3, 11)); // arrays are Cloneable
}

#[test]
fn a_handler_catches_and_an_uncaught_throw_ends_the_thread() {
    let mut a = Asm::new();
    // 0: new T; 3: athrow; 4: pop; 5: bipush 7; 7: ireturn. Any class is
    // throwable here: checking that is chapter 9's verifier's job.
    let code = [0xbb, 0, 2, 0xbf, 0x57, 0x10, 7, 0xac];
    a.method_with(STATIC, "f", "()I", Some((2, 0, &code)), &[[0, 4, 4, 0]]);
    a.static_method("g", "()I", 2, 0, &code);
    let mut vm = a.vm("catch");
    assert_eq!(int(vm.call("T", "f", "()I", &[])), 7);
    let e = vm.call("T", "g", "()I", &[]).unwrap_err();
    assert!(matches!(e.kind, Kind::Thrown(_)));
}

#[test]
fn a_null_pointer_says_what_was_null() {
    let mut a = Asm::new();
    // int[] a = null; return a.length;
    let code = [0x01, 0x4b, 0x2a, 0xbe, 0xac];
    a.static_method("f", "()I", 1, 1, &code);
    // static int g(int[] p) { return p.length; }
    a.static_method("g", "([I)I", 1, 1, &[0x2a, 0xbe, 0xac]);
    let mut vm = a.vm("npe");
    let npe = "java.lang.NullPointerException";
    let e = vm.call("T", "f", "()I", &[]).unwrap_err();
    let m = "Cannot read the array length because \"<local0>\" is null";
    assert_eq!(e.kind, Kind::Exception(npe, m.into()));
    let e = vm.call("T", "g", "([I)I", &[0]).unwrap_err();
    let m = "Cannot read the array length because \"<parameter1>\" is null";
    assert_eq!(e.kind, Kind::Exception(npe, m.into()));
}

#[test]
fn frames_that_take_no_slots_still_overflow() {
    let mut a = Asm::new();
    let f = a.methodref("f", "()V");
    // static void f() { f(); }: no arguments, no locals, no stack.
    a.static_method("f", "()V", 0, 0, &[0xb8, 0, f as u8, 0xb1]);
    let mut vm = a.vm("frames");
    let e = vm.call("T", "f", "()V", &[]).unwrap_err();
    let want = Kind::Exception("java.lang.StackOverflowError", "".into());
    assert_eq!(e.kind, want);
    assert_eq!(e.depth, 1 << 20);
}

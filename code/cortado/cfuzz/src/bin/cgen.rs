//! cgen, chapter 19's program generator: random Java programs whose
//! output depends only on the seed. Each one is arithmetic on int, long
//! and double, control flow (loops, switches, labels), arrays, a small
//! class hierarchy with virtual and interface calls, exceptions thrown
//! and caught, strings, StringBuilder, ArrayList, boxing and the odd
//! lambda; no threads, no clock, no identity hash codes, no hash-order
//! iteration, no floating-point function that the JVMS lets differ
//! (sin, pow...). Every value it computes is printed, or folded into a
//! checksum printed at the end, so that two JVMs that run it differently
//! print different things.
//!
//!   cgen FIRST COUNT DIR    writes DIR/P<seed>.java for seeds FIRST..
#![forbid(unsafe_code)]
#[path = "../rng.rs"]
mod rng;

use rng::Rng;
use std::fmt::Write;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ty {
    Int,
    Long,
    Double,
    Bool,
    Str,
    IntArr,
    LongArr,
    Base,
    List,
    Sb,
}

const VALUES: [Ty; 5] = [Ty::Int, Ty::Long, Ty::Double, Ty::Bool, Ty::Str];

impl Ty {
    fn java(self) -> &'static str {
        match self {
            Ty::Int => "int",
            Ty::Long => "long",
            Ty::Double => "double",
            Ty::Bool => "boolean",
            Ty::Str => "String",
            Ty::IntArr => "int[]",
            Ty::LongArr => "long[]",
            Ty::Base => "Base",
            Ty::List => "java.util.ArrayList<Integer>",
            Ty::Sb => "StringBuilder",
        }
    }
}

#[derive(Debug, Clone)]
struct Var {
    name: String,
    ty: Ty,
    /// A loop counter: read, never written.
    fixed: bool,
}

#[derive(Debug, Clone)]
struct Helper {
    name: String,
    params: Vec<Ty>,
    ret: Ty,
}

struct Gen {
    r: Rng,
    vars: Vec<Var>,
    id: usize,
    depth: usize,
    /// Helpers that the code being written may call.
    callable: usize,
    helpers: Vec<Helper>,
    out: String,
    ind: usize,
    /// Nesting of loops (break and continue are allowed inside).
    loops: Vec<Option<String>>,
    /// Statements nested in statements.
    nest: usize,
    /// Printed values in this method, to label them.
    printed: usize,
    method: String,
    /// Inside a class method: no helpers, no statics but the pure ones.
    in_class: bool,
    /// Inside a helper: loops of at most three turns, so that helpers
    /// calling helpers in loops stay fast.
    small: bool,
}

const MAX_DEPTH: usize = 4;

impl Gen {
    fn fresh(&mut self, prefix: &str) -> String {
        self.id += 1;
        format!("{prefix}{}", self.id)
    }

    fn line(&mut self, s: &str) {
        for _ in 0..self.ind {
            self.out.push_str("    ");
        }
        self.out.push_str(s);
        self.out.push('\n');
    }

    fn var_of(&mut self, ty: Ty, writable: bool) -> Option<String> {
        let v: Vec<&Var> = self
            .vars
            .iter()
            .filter(|v| v.ty == ty && (!writable || !v.fixed))
            .collect();
        if v.is_empty() {
            None
        } else {
            Some(self.r.pick(&v).name.clone())
        }
    }

    fn int_lit(&mut self) -> String {
        match self.r.below(12) {
            0 => "Integer.MAX_VALUE".into(),
            1 => "Integer.MIN_VALUE".into(),
            2 => "0".into(),
            3 => "1".into(),
            4 => "(-1)".into(),
            5 => self
                .r
                .pick(&[
                    "7", "31", "100", "127", "128", "255", "65535", "1000000",
                ])
                .to_string(),
            6 | 7 => {
                let v = self.r.below(2001) as i64 - 1000;
                if v < 0 {
                    format!("({v})")
                } else {
                    v.to_string()
                }
            }
            8 => {
                let v = self.r.next() as i32;
                if v == i32::MIN {
                    "Integer.MIN_VALUE".into()
                } else if v < 0 {
                    format!("({v})")
                } else {
                    v.to_string()
                }
            }
            _ => self.r.below(20).to_string(),
        }
    }

    fn long_lit(&mut self) -> String {
        match self.r.below(9) {
            0 => "Long.MAX_VALUE".into(),
            1 => "Long.MIN_VALUE".into(),
            2 => "0L".into(),
            3 => "(-1L)".into(),
            4 => "4294967296L".into(),
            5 => {
                let v = self.r.next() as i64;
                if v == i64::MIN {
                    "Long.MIN_VALUE".into()
                } else if v < 0 {
                    format!("({v}L)")
                } else {
                    format!("{v}L")
                }
            }
            _ => format!("{}L", self.r.below(10000)),
        }
    }

    fn double_lit(&mut self) -> String {
        self.r
            .pick(&[
                "0.0",
                "(-0.0)",
                "1.0",
                "0.1",
                "1.5",
                "(-2.5)",
                "3.141592653589793",
                "1e10",
                "1e-10",
                "1.7976931348623157E308",
                "4.9E-324",
                "Double.NaN",
                "Double.POSITIVE_INFINITY",
                "Double.NEGATIVE_INFINITY",
                "100.0",
                "(-1e300)",
                "0.3",
                "2.0E9",
                "(-2.147483648E9)",
                "9.223372036854776E18",
            ])
            .to_string()
    }

    fn str_lit(&mut self) -> String {
        self.r
            .pick(&[
                "\"\"",
                "\"a\"",
                "\"abc\"",
                "\"Hello\"",
                "\"x y z\"",
                "\"0123456789\"",
                "\" pad \"",
                "\"cortado\"",
                "\"AaBb\"",
                "\"-42\"",
                "\"a,b,,c\"",
                "\"Aa\"",
                "\"BB\"",
                "\"caf\\u00e9\"",
                "\"\\u4e2d\\u6587\"",
                "\"x\\ud83d\\ude00y\"",
                "\"\\u00c5ngstr\\u00f6m\"",
            ])
            .to_string()
    }

    /// An index into array `a` that is in range.
    fn index(&mut self, len: &str) -> String {
        let i = self.e(Ty::Int);
        if self.r.one_in(25) {
            i
        } else {
            format!("(({i}) & 0x7fffffff) % {len}")
        }
    }

    fn helper_call(&mut self, ret: Ty) -> Option<String> {
        if self.in_class {
            return None;
        }
        let hs: Vec<Helper> = self.helpers[..self.callable]
            .iter()
            .filter(|h| h.ret == ret)
            .cloned()
            .collect();
        if hs.is_empty() {
            return None;
        }
        let h = self.r.pick(&hs).clone();
        let args: Vec<String> = h.params.iter().map(|&t| self.e(t)).collect();
        Some(format!("{}({})", h.name, args.join(", ")))
    }

    fn leaf(&mut self, t: Ty) -> String {
        if !self.r.one_in(3)
            && let Some(v) = self.var_of(t, false)
        {
            return v;
        }
        match t {
            Ty::Int => {
                if !self.in_class && self.r.one_in(5) {
                    return "sI".into();
                }
                self.int_lit()
            }
            Ty::Long => {
                if !self.in_class && self.r.one_in(5) {
                    return "sL".into();
                }
                self.long_lit()
            }
            Ty::Double => self.double_lit(),
            Ty::Bool => self.r.pick(&["true", "false"]).to_string(),
            Ty::Str => {
                if !self.in_class && self.r.one_in(5) {
                    return "sS".into();
                }
                self.str_lit()
            }
            Ty::IntArr => "sA".into(),
            Ty::LongArr => "new long[] {1L, -1L, 3L}".into(),
            Ty::Base => "sO".into(),
            Ty::List => "new java.util.ArrayList<Integer>()".into(),
            Ty::Sb => "new StringBuilder(\"sb\")".into(),
        }
    }

    /// An expression of type `t`.
    fn e(&mut self, t: Ty) -> String {
        if self.depth >= MAX_DEPTH || self.r.one_in(4) {
            return self.leaf(t);
        }
        self.depth += 1;
        let s = match t {
            Ty::Int => self.e_int(),
            Ty::Long => self.e_long(),
            Ty::Double => self.e_double(),
            Ty::Bool => self.e_bool(),
            Ty::Str => self.e_str(),
            _ => self.leaf(t),
        };
        self.depth -= 1;
        s
    }

    fn e_int(&mut self) -> String {
        match self.r.below(22) {
            0..=2 => {
                let op = *self.r.pick(&["+", "-", "*", "&", "|", "^"]);
                format!("({} {op} {})", self.e(Ty::Int), self.e(Ty::Int))
            }
            3 => {
                let op = *self.r.pick(&["<<", ">>", ">>>"]);
                format!("({} {op} {})", self.e(Ty::Int), self.e(Ty::Int))
            }
            4 => {
                let op = *self.r.pick(&["/", "%"]);
                let d = self.e(Ty::Int);
                let d = if self.r.one_in(8) {
                    d
                } else {
                    format!("({d} | 1)")
                };
                format!("({} {op} {d})", self.e(Ty::Int))
            }
            5 => {
                let op = *self.r.pick(&["-", "~"]);
                format!("({op}{})", self.e(Ty::Int))
            }
            6 => match self.r.below(5) {
                0 => format!("((int) {})", self.e(Ty::Long)),
                1 => format!("((int) {})", self.e(Ty::Double)),
                2 => format!("((int) (byte) (int) {})", self.e(Ty::Int)),
                3 => format!("((int) (short) (int) {})", self.e(Ty::Int)),
                _ => format!("((int) (char) (int) {})", self.e(Ty::Int)),
            },
            7 => format!(
                "({} ? {} : {})",
                self.e(Ty::Bool),
                self.e(Ty::Int),
                self.e(Ty::Int)
            ),
            8 | 9 => self
                .helper_call(Ty::Int)
                .unwrap_or_else(|| self.leaf(Ty::Int)),
            10 => {
                if let Some(a) = self.var_of(Ty::IntArr, false) {
                    let i = self.index(&format!("{a}.length"));
                    format!("{a}[{i}]")
                } else if self.in_class {
                    self.leaf(Ty::Int)
                } else {
                    let i = self.index("sA.length");
                    format!("sA[{i}]")
                }
            }
            11 | 12 => {
                let a = self.e(Ty::Int);
                let b = self.e(Ty::Int);
                match self.r.below(16) {
                    0 => format!("Math.abs({a})"),
                    1 => format!("Math.max({a}, {b})"),
                    2 => format!("Math.min({a}, {b})"),
                    3 => format!("Math.floorMod({a}, ({b} | 1))"),
                    4 => format!("Integer.bitCount({a})"),
                    5 => format!("Integer.reverse({a})"),
                    6 => format!("Integer.rotateLeft({a}, {b})"),
                    7 => format!("Integer.numberOfLeadingZeros({a})"),
                    8 => format!("Integer.compare({a}, {b})"),
                    9 => format!("Integer.signum({a})"),
                    10 => format!("Integer.divideUnsigned({a}, ({b} | 1))"),
                    11 => format!("Math.floorDiv({a}, ({b} | 1))"),
                    12 => format!("Integer.parseInt(Integer.toString({a}))"),
                    13 => format!("Integer.highestOneBit({a})"),
                    14 => format!(
                        "Long.compare({}, {})",
                        self.e(Ty::Long),
                        self.e(Ty::Long)
                    ),
                    _ => format!(
                        "Double.compare({}, {})",
                        self.e(Ty::Double),
                        self.e(Ty::Double)
                    ),
                }
            }
            13 => {
                let s = self.e(Ty::Str);
                match self.r.below(5) {
                    0 => format!("{s}.length()"),
                    1 => format!("{s}.hashCode()"),
                    2 => format!(
                        "{s}.indexOf('{}')",
                        self.r.pick(&['a', 'b', ' ', '0', 'c'])
                    ),
                    3 => format!("{s}.compareTo({})", self.e(Ty::Str)),
                    _ => format!(
                        "((int) \"0123456789abcdef\".charAt({} & 15))",
                        self.e(Ty::Int)
                    ),
                }
            }
            14 | 15 => {
                if let Some(o) = self.var_of(Ty::Base, false) {
                    match self.r.below(4) {
                        0 => format!("{o}.m({})", self.e(Ty::Int)),
                        1 => format!("{o}.f"),
                        2 => format!("{o}.area()"),
                        _ => format!("{o}.twice()"),
                    }
                } else {
                    self.leaf(Ty::Int)
                }
            }
            16 => {
                if let Some(l) = self.var_of(Ty::List, false) {
                    if self.r.one_in(2) {
                        format!("{l}.size()")
                    } else {
                        let i = self.e(Ty::Int);
                        format!(
                            "{l}.get(({i} & 0x7fffffff) % ({l}.size() + 1))"
                        )
                    }
                } else {
                    self.leaf(Ty::Int)
                }
            }
            17 => {
                if let Some(v) = self.var_of(Ty::Int, true) {
                    match self.r.below(4) {
                        0 => format!("({v}++)"),
                        1 => format!("(--{v})"),
                        2 => format!("({v} += {})", self.e(Ty::Int)),
                        _ => format!("({v} = {})", self.e(Ty::Int)),
                    }
                } else {
                    self.leaf(Ty::Int)
                }
            }
            18 => {
                if let Some(s) = self.var_of(Ty::Sb, false) {
                    format!("{s}.length()")
                } else {
                    format!(
                        "Short.toUnsignedInt((short) (int) {})",
                        self.e(Ty::Int)
                    )
                }
            }
            19 if self.r.one_in(3) => {
                // Overflow throws: rarely, or most blocks end here.
                let a = self.e(Ty::Int);
                let b = self.e(Ty::Int);
                let op = *self.r.pick(&[
                    "addExact",
                    "multiplyExact",
                    "subtractExact",
                ]);
                format!("Math.{op}({a}, {b})")
            }
            20 => {
                let x = self.e(Ty::Int);
                format!("Integer.valueOf({x}).hashCode()")
            }
            _ => self.leaf(Ty::Int),
        }
    }

    fn e_long(&mut self) -> String {
        match self.r.below(14) {
            0..=2 => {
                let op = *self.r.pick(&["+", "-", "*", "&", "|", "^"]);
                format!("({} {op} {})", self.e(Ty::Long), self.e(Ty::Long))
            }
            3 => {
                let op = *self.r.pick(&["<<", ">>", ">>>"]);
                format!("({} {op} {})", self.e(Ty::Long), self.e(Ty::Int))
            }
            4 => {
                let op = *self.r.pick(&["/", "%"]);
                let d = self.e(Ty::Long);
                let d = if self.r.one_in(8) {
                    d
                } else {
                    format!("({d} | 1L)")
                };
                format!("({} {op} {d})", self.e(Ty::Long))
            }
            5 => format!("((long) {})", self.e(Ty::Int)),
            6 => format!("((long) {})", self.e(Ty::Double)),
            7 => format!("({} * {}L)", self.e(Ty::Int), self.r.below(100000)),
            8 => self
                .helper_call(Ty::Long)
                .unwrap_or_else(|| self.leaf(Ty::Long)),
            9 => {
                let a = self.e(Ty::Long);
                match self.r.below(7) {
                    0 => format!("Long.reverse({a})"),
                    1 => format!("Long.rotateRight({a}, {})", self.e(Ty::Int)),
                    2 => format!("Math.abs({a})"),
                    3 => format!("Math.round({})", self.e(Ty::Double)),
                    4 => format!("Long.parseLong(Long.toString({a}, 7), 7)"),
                    5 => {
                        format!("Math.multiplyHigh({a}, {})", self.e(Ty::Long))
                    }
                    _ => format!(
                        "Long.remainderUnsigned({a}, ({} | 1L))",
                        self.e(Ty::Long)
                    ),
                }
            }
            10 => format!(
                "({} ? {} : {})",
                self.e(Ty::Bool),
                self.e(Ty::Long),
                self.e(Ty::Long)
            ),
            11 => {
                if let Some(a) = self.var_of(Ty::LongArr, false) {
                    let i = self.index(&format!("{a}.length"));
                    format!("{a}[{i}]")
                } else {
                    self.leaf(Ty::Long)
                }
            }
            12 => {
                if !self.in_class && self.r.one_in(2) {
                    format!(
                        "rec({} & 31, {})",
                        self.e(Ty::Int),
                        self.e(Ty::Long)
                    )
                } else {
                    format!("Double.doubleToLongBits({})", self.e(Ty::Double))
                }
            }
            _ => self.leaf(Ty::Long),
        }
    }

    fn e_double(&mut self) -> String {
        match self.r.below(16) {
            0..=2 => {
                let op = *self.r.pick(&["+", "-", "*", "/", "%"]);
                format!("({} {op} {})", self.e(Ty::Double), self.e(Ty::Double))
            }
            3 => format!("((double) {})", self.e(Ty::Int)),
            4 => format!("((double) {})", self.e(Ty::Long)),
            5 => format!("((double) (float) {})", self.e(Ty::Double)),
            6 => {
                let f = *self
                    .r
                    .pick(&["sqrt", "abs", "floor", "ceil", "rint", "signum"]);
                format!("Math.{f}({})", self.e(Ty::Double))
            }
            7 => format!(
                "Math.{}({}, {})",
                self.r.pick(&["max", "min", "copySign"]),
                self.e(Ty::Double),
                self.e(Ty::Double)
            ),
            8 => self
                .helper_call(Ty::Double)
                .unwrap_or_else(|| self.leaf(Ty::Double)),
            9 => format!(
                "({} ? {} : {})",
                self.e(Ty::Bool),
                self.e(Ty::Double),
                self.e(Ty::Double)
            ),
            10 => format!(
                "Double.parseDouble(Double.toString({}))",
                self.e(Ty::Double)
            ),
            11 | 12 => {
                // StrictMath is fdlibm, ported to Java in JDK 21: the
                // same bits on every JVM (Math.sin may use other code).
                let f = *self.r.pick(&[
                    "sin", "cos", "tan", "exp", "log", "log10", "cbrt", "atan",
                    "sinh", "tanh", "expm1", "log1p",
                ]);
                format!("StrictMath.{f}({})", self.e(Ty::Double))
            }
            13 => {
                let f =
                    *self.r.pick(&["pow", "atan2", "hypot", "IEEEremainder"]);
                format!(
                    "StrictMath.{f}({}, {})",
                    self.e(Ty::Double),
                    self.e(Ty::Double)
                )
            }
            14 => format!(
                "new java.util.Random({}).nextDouble()",
                self.e(Ty::Long)
            ),
            _ => {
                format!("({} * 0.5 + {})", self.e(Ty::Int), self.e(Ty::Double))
            }
        }
    }

    fn e_bool(&mut self) -> String {
        let cmp = *self.r.pick(&["<", "<=", ">", ">=", "==", "!="]);
        match self.r.below(12) {
            0 | 1 => format!("({} {cmp} {})", self.e(Ty::Int), self.e(Ty::Int)),
            2 => format!("({} {cmp} {})", self.e(Ty::Long), self.e(Ty::Long)),
            3 => {
                format!("({} {cmp} {})", self.e(Ty::Double), self.e(Ty::Double))
            }
            4 => format!("(!{})", self.e(Ty::Bool)),
            5 => {
                let op = *self.r.pick(&["&&", "||", "^", "&", "|"]);
                format!("({} {op} {})", self.e(Ty::Bool), self.e(Ty::Bool))
            }
            6 => {
                if let Some(o) = self.var_of(Ty::Base, false) {
                    let c = *self.r.pick(&["A", "B", "C", "Shape"]);
                    format!("({o} instanceof {c})")
                } else {
                    self.leaf(Ty::Bool)
                }
            }
            7 => format!("{}.equals({})", self.e(Ty::Str), self.e(Ty::Str)),
            8 => format!("Double.isNaN({})", self.e(Ty::Double)),
            9 => format!("{}.isEmpty()", self.e(Ty::Str)),
            10 => {
                if let Some(l) = self.var_of(Ty::List, false) {
                    format!("{l}.contains({})", self.e(Ty::Int))
                } else {
                    format!(
                        "{}.startsWith({})",
                        self.e(Ty::Str),
                        self.str_lit()
                    )
                }
            }
            _ => self.leaf(Ty::Bool),
        }
    }

    fn e_str(&mut self) -> String {
        match self.r.below(16) {
            0 | 1 => format!("({} + {})", self.e(Ty::Str), self.e(Ty::Str)),
            2 => {
                let t = *self.r.pick(&VALUES);
                format!("({} + \":\" + {})", self.e(Ty::Str), self.e(t))
            }
            3 => {
                let t =
                    *self.r.pick(&[Ty::Int, Ty::Long, Ty::Double, Ty::Bool]);
                format!("String.valueOf({})", self.e(t))
            }
            4 => {
                let s = self.e(Ty::Str);
                let i = self.e(Ty::Int);
                format!("{s}.substring(Math.min(({i}) & 7, {s}.length()))")
            }
            5 => {
                let s = self.e(Ty::Str);
                match self.r.below(5) {
                    0 => format!("{s}.toUpperCase()"),
                    1 => format!("{s}.trim()"),
                    2 => format!("{s}.replace('a', 'z')"),
                    3 => format!("{s}.repeat({} & 3)", self.e(Ty::Int)),
                    _ => {
                        format!("String.join(\"-\", {s}, {})", self.e(Ty::Str))
                    }
                }
            }
            6 => {
                let i = self.e(Ty::Int);
                match self.r.below(4) {
                    0 => format!("Integer.toHexString({i})"),
                    1 => format!("Integer.toBinaryString({i})"),
                    2 => format!("Long.toString({}, 36)", self.e(Ty::Long)),
                    _ => format!("Integer.toString({i}, 7)"),
                }
            }
            7 => {
                if let Some(o) = self.var_of(Ty::Base, false) {
                    format!("{o}.toString()")
                } else {
                    self.leaf(Ty::Str)
                }
            }
            8 => {
                if let Some(a) = self.var_of(Ty::IntArr, false) {
                    format!("java.util.Arrays.toString({a})")
                } else if let Some(l) = self.var_of(Ty::List, false) {
                    format!("{l}.toString()")
                } else {
                    self.leaf(Ty::Str)
                }
            }
            9 => {
                if let Some(s) = self.var_of(Ty::Sb, false) {
                    format!("{s}.toString()")
                } else {
                    self.leaf(Ty::Str)
                }
            }
            10 => format!(
                "({} ? {} : {})",
                self.e(Ty::Bool),
                self.e(Ty::Str),
                self.e(Ty::Str)
            ),
            11 => self
                .helper_call(Ty::Str)
                .unwrap_or_else(|| self.leaf(Ty::Str)),
            12 => format!("Double.toString({})", self.e(Ty::Double)),
            13 if self.r.one_in(3) => {
                format!(
                    "String.format(\"%d|%08x\", {}, {})",
                    self.e(Ty::Int),
                    self.e(Ty::Int)
                )
            }
            14 => format!("(\"\" + (char) ('a' + ({} & 15)))", self.e(Ty::Int)),
            _ => self.leaf(Ty::Str),
        }
    }

    // Statements.

    fn print(&mut self, t: Ty) {
        let x = self.e(t);
        self.emit(t, x);
    }

    /// Prints `x` with a label, or, inside a loop, folds it into the
    /// checksum.
    fn emit(&mut self, t: Ty, x: String) {
        self.printed += 1;
        if self.loops.is_empty() {
            let label = format!("{}.{}", self.method, self.printed);
            self.line(&format!("p(\"{label}\", {x});"));
        } else {
            let folded = match t {
                Ty::Double => format!("Double.doubleToLongBits({x})"),
                Ty::Bool => format!("(({x}) ? 1 : 0)"),
                Ty::Str => format!("({x}).hashCode()"),
                _ => x,
            };
            self.line(&format!("acc({folded});"));
        }
    }

    fn declare(&mut self, t: Ty) {
        let name = self.fresh(match t {
            Ty::Int => "i",
            Ty::Long => "l",
            Ty::Double => "d",
            Ty::Bool => "z",
            Ty::Str => "s",
            Ty::IntArr => "ia",
            Ty::LongArr => "la",
            Ty::Base => "o",
            Ty::List => "list",
            Ty::Sb => "sb",
        });
        let init = match t {
            Ty::IntArr => {
                if self.r.one_in(2) {
                    format!("new int[1 + ({} & 7)]", self.e(Ty::Int))
                } else {
                    let v: Vec<String> = (0..1 + self.r.below(5))
                        .map(|_| self.e(Ty::Int))
                        .collect();
                    format!("{{{}}}", v.join(", "))
                }
            }
            Ty::LongArr => format!("new long[1 + ({} & 7)]", self.e(Ty::Int)),
            Ty::Base => self.new_object(),
            Ty::List => "new java.util.ArrayList<>()".into(),
            Ty::Sb => format!("new StringBuilder({})", self.e(Ty::Str)),
            _ => self.e(t),
        };
        self.line(&format!("{} {name} = {init};", t.java()));
        self.vars.push(Var {
            name,
            ty: t,
            fixed: false,
        });
    }

    fn new_object(&mut self) -> String {
        let c = *self.r.pick(&["A", "B", "C"]);
        format!("new {c}({})", self.e(Ty::Int))
    }

    fn assign(&mut self) {
        let t = *self.r.pick(&[
            Ty::Int,
            Ty::Int,
            Ty::Long,
            Ty::Double,
            Ty::Str,
            Ty::Base,
        ]);
        let Some(v) = self.var_of(t, true) else {
            self.declare(t);
            return;
        };
        let s = match t {
            Ty::Int => {
                let op = *self.r.pick(&[
                    "=", "+=", "-=", "*=", "^=", "<<=", ">>>=", "/=", "%=",
                ]);
                if op == "/=" || op == "%=" {
                    format!("{v} {op} ({} | 1);", self.e(Ty::Int))
                } else if self.r.one_in(6) {
                    // Compound assignment narrows: int += long.
                    format!("{v} += {};", self.e(Ty::Long))
                } else {
                    format!("{v} {op} {};", self.e(Ty::Int))
                }
            }
            Ty::Long => format!(
                "{v} {} {};",
                self.r.pick(&["=", "+=", "*=", "|="]),
                self.e(Ty::Long)
            ),
            Ty::Double => format!(
                "{v} {} {};",
                self.r.pick(&["=", "+=", "*=", "/="]),
                self.e(Ty::Double)
            ),
            Ty::Str => {
                // Capped, or a loop that doubles a string runs out of
                // memory.
                let x = self.value();
                format!(
                    "{v} += {x}; if ({v}.length() > 100) {v} = \
                        {v}.substring(50);"
                )
            }
            _ => format!("{v} = {};", self.new_object()),
        };
        self.line(&s);
    }

    fn block(&mut self, n: usize) {
        let mark = self.vars.len();
        self.ind += 1;
        for _ in 0..n {
            self.stmt();
        }
        self.ind -= 1;
        self.vars.truncate(mark);
    }

    fn stmt(&mut self) {
        let deep = self.nest >= 3;
        let k = if deep {
            self.r.below(9)
        } else {
            self.r.below(25)
        };
        match k {
            0 | 1 => {
                let t = *self.r.pick(&[
                    Ty::Int,
                    Ty::Int,
                    Ty::Long,
                    Ty::Double,
                    Ty::Bool,
                    Ty::Str,
                    Ty::IntArr,
                    Ty::LongArr,
                    Ty::Base,
                    Ty::List,
                    Ty::Sb,
                ]);
                self.declare(t);
            }
            2 | 3 => self.assign(),
            4..=6 => {
                let t = *self.r.pick(&VALUES);
                self.print(t);
            }
            7 => {
                // Array, list and builder updates.
                if let Some(a) = self.var_of(Ty::IntArr, false) {
                    let i = self.index(&format!("{a}.length"));
                    let x = self.e(Ty::Int);
                    self.line(&format!("{a}[{i}] = {x};"));
                } else if let Some(a) = self.var_of(Ty::LongArr, false) {
                    let i = self.index(&format!("{a}.length"));
                    let x = self.e(Ty::Long);
                    self.line(&format!("{a}[{i}] += {x};"));
                } else {
                    self.declare(Ty::IntArr);
                }
            }
            8 => {
                if let Some(l) = self.var_of(Ty::List, false) {
                    let s = match self.r.below(4) {
                        0 | 1 => format!("{l}.add({});", self.e(Ty::Int)),
                        2 => format!("java.util.Collections.sort({l});"),
                        _ => format!(
                            "{l}.remove(Integer.valueOf({}));",
                            self.e(Ty::Int)
                        ),
                    };
                    self.line(&s);
                } else if let Some(s) = self.var_of(Ty::Sb, false) {
                    let t = *self.r.pick(&VALUES);
                    let x = self.e(t);
                    let st = match self.r.below(3) {
                        0 => format!("{s}.append({x}).append(',');"),
                        1 => format!("{s}.insert(0, {x});"),
                        _ => format!("{s}.reverse();"),
                    };
                    self.line(&st);
                    self.line(&format!(
                        "if ({s}.length() > 200) {s}.setLength(100);"
                    ));
                } else {
                    let t = *self.r.pick(&[Ty::List, Ty::Sb]);
                    self.declare(t);
                }
            }
            9 | 10 => {
                let c = self.e(Ty::Bool);
                self.line(&format!("if ({c}) {{"));
                self.sub(3);
                if self.r.one_in(2) {
                    self.line("} else {");
                    self.sub(3);
                }
                self.line("}");
            }
            11 | 12 => self.for_loop(),
            13 => self.while_loop(),
            14 => self.switch(),
            15 => self.try_stmt(),
            16 => {
                let c = self.e(Ty::Bool);
                let m = self.e(Ty::Str);
                let code = self.e(Ty::Int);
                self.line(&format!("if ({c}) throw new MyEx({m}, {code});"));
            }
            17 => {
                if !self.loops.is_empty() {
                    let c = self.e(Ty::Bool);
                    let which = self.r.pick(&self.loops.clone()).clone();
                    let kw = *self.r.pick(&["break", "continue"]);
                    match which {
                        Some(l) if self.r.one_in(2) => {
                            self.line(&format!("if ({c}) {kw} {l};"))
                        }
                        _ => self.line(&format!("if ({c}) {kw};")),
                    }
                } else {
                    self.print(Ty::Int);
                }
            }
            18 => {
                // A cast that may fail, and interface and virtual calls.
                if let Some(o) = self.var_of(Ty::Base, false) {
                    let c = *self.r.pick(&["A", "B", "C"]);
                    let safe = self.r.one_in(2);
                    let x = self.e(Ty::Int);
                    if safe {
                        self.line(&format!(
                            "if ({o} instanceof {c} q) acc(q.m({x}));"
                        ));
                    } else if self.r.one_in(3) {
                        // A null receiver: the helpful message names it.
                        let n = self.fresh("nul");
                        let cond = self.e(Ty::Bool);
                        self.line(&format!("Base {n} = null;"));
                        self.line(&format!("if ({cond}) {n} = {o};"));
                        self.line(&format!("acc({n}.f + {n}.m({x}));"));
                    } else {
                        self.line(&format!("acc((({c}) {o}).m({x}));"));
                    }
                } else {
                    self.declare(Ty::Base);
                }
            }
            19 => self.lambda(),
            22..=24 => self.feature(),
            20 => {
                let x = self.e(Ty::Int);
                let lock = self
                    .var_of(Ty::Base, false)
                    .unwrap_or_else(|| "@SELF@.class".into());
                self.line(&format!("synchronized ({lock}) {{ acc({x}); }}"));
            }
            _ => {
                // Boxing: equal values, maybe the same box.
                let a = self.e(Ty::Int);
                let b = self.e(Ty::Int);
                let n = self.fresh("bx");
                self.line(&format!("Integer {n} = {a}, {n}b = {b};"));
                self.line(&format!(
                    "acc(({n} == {n}b ? 1 : 0) + ({n}.equals({n}b) ? 2 : 0) + \
                        {n}.compareTo({n}b));"
                ));
            }
        }
    }

    /// A nested block of one to `max` statements.
    fn sub(&mut self, max: usize) {
        self.nest += 1;
        let n = 1 + self.r.below(max);
        self.block(n);
        self.nest -= 1;
    }

    /// An expression of any of the value types.
    fn value(&mut self) -> String {
        let t = *self.r.pick(&VALUES);
        self.e(t)
    }

    fn for_loop(&mut self) {
        let i = self.fresh("k");
        let n = 1 + self.r.below(if self.small {
            3
        } else if self.loops.is_empty() {
            12
        } else {
            5
        });
        let label = if self.r.one_in(3) {
            Some(self.fresh("L"))
        } else {
            None
        };
        let head = format!("for (int {i} = 0; {i} < {n}; {i}++) {{");
        match &label {
            Some(l) => self.line(&format!("{l}: {head}")),
            None => self.line(&head),
        }
        self.vars.push(Var {
            name: i,
            ty: Ty::Int,
            fixed: true,
        });
        self.loops.push(label);
        self.sub(4);
        self.loops.pop();
        self.vars.pop();
        self.line("}");
    }

    fn while_loop(&mut self) {
        let w = self.fresh("w");
        let n = 1 + self.r.below(if self.small { 3 } else { 8 });
        self.line(&format!("int {w} = {n};"));
        let do_while = self.r.one_in(2);
        if do_while {
            self.line("do {");
        } else {
            self.line(&format!("while ({w}-- > 0) {{"));
        }
        self.vars.push(Var {
            name: w.clone(),
            ty: Ty::Int,
            fixed: true,
        });
        self.loops.push(None);
        self.sub(3);
        self.loops.pop();
        if do_while {
            self.line(&format!("}} while (--{w} > 0);"));
        } else {
            self.line("}");
        }
    }

    fn switch(&mut self) {
        match self.r.below(3) {
            0 => {
                // Dense keys: a tableswitch; sparse: a lookupswitch.
                let dense = self.r.one_in(2);
                let x = self.e(Ty::Int);
                let sel = if dense { format!("({x}) & 7") } else { x };
                self.line(&format!("switch ({sel}) {{"));
                let mut keys: Vec<i64> = if dense {
                    (0..8).filter(|_| self.r.one_in(2)).collect()
                } else {
                    (0..1 + self.r.below(5))
                        .map(|_| self.r.below(4001) as i64 - 2000)
                        .collect()
                };
                keys.sort();
                keys.dedup();
                for k in keys {
                    self.line(&format!("case {k}:"));
                    self.sub(2);
                    if !self.r.one_in(4) {
                        self.line("    break;");
                    }
                }
                self.line("default:");
                self.sub(1);
                self.line("}");
            }
            1 => {
                let x = self.e(Ty::Str);
                self.line(&format!("switch ({x}) {{"));
                let mut used = Vec::new();
                for _ in 0..1 + self.r.below(4) {
                    let s = self.str_lit();
                    if used.contains(&s) {
                        continue;
                    }
                    used.push(s.clone());
                    self.line(&format!("case {s}:"));
                    self.sub(1);
                    self.line("    break;");
                }
                self.line("default:");
                self.sub(1);
                self.line("}");
            }
            _ => {
                let n = self.fresh("sw");
                let x = self.e(Ty::Int);
                let a = self.e(Ty::Int);
                let b = self.e(Ty::Int);
                let c = self.e(Ty::Int);
                self.line(&format!(
                    "int {n} = switch (({x}) & 3) {{ case 0 -> {a}; case 1, 2 \
                        -> {b}; default -> {c}; }};"
                ));
                self.vars.push(Var {
                    name: n,
                    ty: Ty::Int,
                    fixed: false,
                });
            }
        }
    }

    fn try_stmt(&mut self) {
        self.line("try {");
        self.sub(4);
        let e = self.fresh("e");
        self.line(&format!("}} catch (MyEx {e}) {{"));
        self.ind += 1;
        self.line(&format!("acc({e}.code);"));
        self.line(&format!("p(\"{}.x\", {e}.getMessage());", self.method));
        self.ind -= 1;
        if self.r.one_in(2) {
            let e = self.fresh("e");
            self.line(&format!(
                "}} catch (ArithmeticException | \
                    ArrayIndexOutOfBoundsException {e}) {{"
            ));
            self.line(&format!(
                "    p(\"{}.y\", {e}.toString());",
                self.method
            ));
        }
        if self.r.one_in(2) {
            let e = self.fresh("e");
            self.line(&format!("}} catch (RuntimeException {e}) {{"));
            self.line(&format!(
                "    p(\"{}.z\", {e}.toString());",
                self.method
            ));
        }
        if self.r.one_in(2) {
            self.line("} finally {");
            let saved = std::mem::take(&mut self.loops);
            self.sub(1);
            self.loops = saved;
        }
        self.line("}");
    }

    /// One of the language and library features the expressions do not
    /// reach: enums, records, sealed types and pattern switches, class
    /// initialization (and its failure), deep recursion and stack
    /// overflow, finally and return, default methods, varargs, arrays of
    /// every kind, floats, regular expressions, sorting, stack traces.
    fn feature(&mut self) {
        let l = format!("\"{}.f{}\"", self.method, self.printed);
        let i = self.e(Ty::Int);
        let mut k = self.r.below(37);
        // Deep recursion and stack overflows once, not in every turn of
        // a loop.
        if (k == 5 || k == 6) && (!self.loops.is_empty() || self.small) {
            k = 7;
        }
        match k {
            0 => {
                let c = *self.r.pick(&["RED", "GREEN", "BLUE"]);
                self.emit(
                    Ty::Int,
                    format!("Color.values()[({i} & 0x7fffffff) % 3].code()"),
                );
                self.line(&format!(
                    "switch (Color.{c}) {{ case RED -> acc({i}); case GREEN -> \
                        acc(Color.valueOf(\"BLUE\").ordinal()); default -> \
                        acc(Color.{c}.name().hashCode()); }}"
                ));
            }
            1 => {
                let (lg, st) = (self.e(Ty::Long), self.e(Ty::Str));
                let n = self.fresh("pt");
                self.line(&format!("Pt {n} = new Pt({i}, {lg}, {st});"));
                self.emit(Ty::Str, format!("{n}.toString()"));
                self.emit(Ty::Int, format!("{n}.hashCode()"));
                self.emit(
                    Ty::Bool,
                    format!("{n}.equals(new Pt({n}.x(), {n}.y(), {n}.s()))"),
                );
            }
            2 => {
                let j = self.e(Ty::Int);
                let n = self.fresh("ex");
                self.line(&format!(
                    "Expr {n} = new Add(new Num({i}), new Neg(new Add(new \
                        Num({j}), new Num(3))));"
                ));
                self.emit(Ty::Int, format!("eval({n})"));
                self.emit(Ty::Str, format!("{n}.toString()"));
            }
            3 => self.emit(Ty::Int, "Init2.w + Init1.v".into()),
            4 => {
                self.line(&format!(
                    "try {{ acc(Bad.v); }} catch (Throwable t) {{ p({l}, \
                        t.toString()); }}"
                ));
            }
            5 => {
                let n = *self.r.pick(&["10", "100", "1000", "2500"]);
                self.emit(Ty::Int, format!("deep({n})"));
            }
            6 => {
                self.line(&format!(
                    "try {{ acc(inf(0)); }} catch (StackOverflowError e) {{ \
                        p({l}, \"stack overflow\"); }}"
                ));
            }
            7 => {
                self.emit(Ty::Int, format!("fin({i})"));
                let j = self.e(Ty::Int);
                self.emit(Ty::Int, format!("finOverride({j})"));
            }
            8 => self.emit(Ty::Str, "new Both().name()".into()),
            9 => {
                let j = self.e(Ty::Int);
                self.emit(Ty::Int, format!("varargs({i}, {j}, 3) + varargs()"));
            }
            10 => {
                let n = self.fresh("g");
                let j = self.e(Ty::Int);
                self.line(&format!(
                    "int[][] {n} = new int[1 + ({i} & 3)][1 + ({j} & 3)];"
                ));
                let x = self.e(Ty::Int);
                self.line(&format!("{n}[{n}.length - 1][0] += {x};"));
                self.emit(
                    Ty::Str,
                    format!("java.util.Arrays.deepToString({n})"),
                );
            }
            11 => {
                let n = self.fresh("c");
                let a = self
                    .var_of(Ty::IntArr, false)
                    .unwrap_or_else(|| "sA".into());
                self.line(&format!("int[] {n} = {a}.clone();"));
                self.line(&format!(
                    "System.arraycopy({n}, 0, {n}, 1, {n}.length - 1);"
                ));
                self.emit(Ty::Str, format!("java.util.Arrays.toString({n})"));
                self.line(&format!("java.util.Arrays.sort({n});"));
                self.emit(
                    Ty::Int,
                    format!(
                        "java.util.Arrays.hashCode({n}) + \
                    java.util.Arrays.binarySearch({n}, {i})"
                    ),
                );
            }
            12 => {
                let n = self.fresh("cs");
                let st = self.e(Ty::Str);
                self.line(&format!("char[] {n} = {st}.toCharArray();"));
                self.line(&format!("java.util.Arrays.sort({n});"));
                self.emit(
                    Ty::Str,
                    format!(
                        "new String({n}) + \
                    String.valueOf({n}, 0, {n}.length / 2)"
                    ),
                );
            }
            13 => {
                let n = self.fresh("os");
                self.line(&format!("Object[] {n} = new String[2];"));
                self.line(&format!(
                    "try {{ {n}[1] = Integer.valueOf({i}); }} catch \
                        (ArrayStoreException e) {{ p({l}, e.toString()); }}"
                ));
            }
            14 => {
                self.line(&format!(
                    "try {{ acc(new int[({i}) | Integer.MIN_VALUE].length); }} \
                        catch (NegativeArraySizeException e) {{ p({l}, \
                        e.toString()); }}"
                ));
            }
            15 => {
                let st = self.e(Ty::Str);
                self.line(&format!(
                    "try {{ acc(Integer.parseInt({st})); }} catch \
                        (NumberFormatException e) {{ p({l}, e.getMessage()); }}"
                ));
            }
            16 | 17 => {
                let n = self.fresh("fl");
                let d = self.e(Ty::Double);
                self.line(&format!("float {n} = (float) {d};"));
                let k = *self.r.pick(&[
                    "0.1f",
                    "3.5f",
                    "(-2.0f)",
                    "Float.NaN",
                    "1e30f",
                    "Float.MIN_VALUE",
                ]);
                let op = *self.r.pick(&["+", "-", "*", "/", "%"]);
                self.emit(Ty::Str, format!("Float.toString({n} {op} {k})"));
                self.emit(
                    Ty::Int,
                    format!(
                        "(int) {n} + Float.compare({n}, {k}) + Math.round({n})"
                    ),
                );
                self.emit(
                    Ty::Long,
                    format!("(long) ({n} * {k}) + Float.floatToIntBits({n})"),
                );
                self.emit(Ty::Bool, format!("({n} < {k}) || ({n} >= {k})"));
            }
            18 => {
                let st = self.e(Ty::Str);
                let d = self.e(Ty::Double);
                let lg = self.e(Ty::Long);
                self.emit(Ty::Str, format!(
                    "String.format(\"%5.2f|%s|%-4d|%x|%e\", {d}, {st}, {i}, \
                        {lg}, {d})"
                ));
            }
            19 => {
                let st = self.e(Ty::Str);
                self.emit(
                    Ty::Str,
                    format!("{st}.replaceAll(\"[a-c]+\", \"#\")"),
                );
                self.emit(
                    Ty::Str,
                    format!("java.util.Arrays.toString({st}.split(\",\"))"),
                );
                self.emit(
                    Ty::Int,
                    format!("{st}.chars().sum() + {st}.lastIndexOf('a')"),
                );
            }
            20 => {
                let (a, b, c) =
                    (self.e(Ty::Str), self.e(Ty::Str), self.e(Ty::Str));
                let n = self.fresh("ls");
                self.line(&format!(
                    "java.util.List<String> {n} = new \
                        java.util.ArrayList<>(java.util.List.of({a}, {b}, \
                        {c}));"
                ));
                self.line(&format!(
                    "{n}.sort(java.util.Comparator.comparing(String::length).\
                        thenComparing(java.util.Comparator.reverseOrder()));"
                ));
                self.emit(Ty::Str, format!("{n}.toString()"));
            }
            21 => {
                let n = self.fresh("vs");
                let v: Vec<String> = (0..2 + self.r.below(6))
                    .map(|_| format!("new Ver({})", self.e(Ty::Int)))
                    .collect();
                self.line(&format!("Ver[] {n} = {{{}}};", v.join(", ")));
                self.line(&format!("java.util.Arrays.sort({n});"));
                self.emit(Ty::Str, format!("java.util.Arrays.toString({n})"));
            }
            22 => {
                let o =
                    self.var_of(Ty::Base, false).unwrap_or_else(|| "sO".into());
                self.emit(
                    Ty::Str,
                    format!(
                        "{o}.getClass().getName() + new \
                        int[0].getClass().getName() + \
                        String[][].class.getName() + \
                        {o}.getClass().getSuperclass().getSimpleName()"
                    ),
                );
            }
            23 => {
                let n = self.fresh("t");
                self.line(&format!(
                    "try {{ throw new MyEx(\"st\", {i}); }} catch (MyEx {n}) \
                        {{ StackTraceElement e0 = {n}.getStackTrace()[0]; \
                        p({l}, e0.getMethodName() + \":\" + e0.getLineNumber() \
                        + \":\" + {n}.getStackTrace().length); }}"
                ));
            }
            24 => {
                let (a, b) = (self.e(Ty::Long), self.e(Ty::Double));
                self.emit(
                    Ty::Int,
                    format!(
                        "java.util.Objects.hash({i}, {a}, {b}) + \
                        Long.hashCode({a}) + Double.hashCode({b}) + \
                        Boolean.hashCode({i} > 0)"
                    ),
                );
                self.emit(
                    Ty::Bool,
                    format!("Long.valueOf({a}) == Long.valueOf({a})"),
                );
            }
            25 => {
                let n = self.fresh("lb");
                let c = self.e(Ty::Bool);
                self.line(&format!("{n}: {{ if ({c}) break {n}; acc({i}); }}"));
            }
            26 => {
                let n = self.fresh("ch");
                let st = self.e(Ty::Str);
                self.line(&format!("String {n} = {st} + \"q\";"));
                self.line(&format!(
                    "switch ({n}.charAt(0)) {{ case 'a' -> acc(1); case 'H', \
                        'x' -> acc(2); case '0' -> \
                        acc(Character.getNumericValue({n}.charAt(0))); default \
                        -> acc(Character.isLetter({n}.charAt(0)) ? \
                        Character.toUpperCase({n}.charAt(0)) : 7); }}"
                ));
            }
            27 => {
                let v: Vec<String> =
                    (0..20 + self.r.below(20)).map(|_| self.value()).collect();
                self.emit(Ty::Str, format!("\"\" + {}", v.join(" + \"/\" + ")));
            }
            28 => {
                self.emit(
                    Ty::Int,
                    format!("new P().new Inner({i}).get() + Inner.twice({i})"),
                );
            }
            30 => {
                let (a, b) = (self.e(Ty::Long), self.e(Ty::Long));
                self.emit(
                    Ty::Str,
                    format!(
                        "java.math.BigInteger.valueOf({a}).multiply(java.math.\
                        BigInteger.valueOf({b})).pow(1 + ({i} & 3)).toString(7)"
                    ),
                );
                let d = self.e(Ty::Double);
                self.emit(
                    Ty::Str,
                    format!(
                        "(Double.isFinite({d}) ? new \
                        java.math.BigDecimal({d}).setScale(4, \
                        java.math.RoundingMode.HALF_EVEN).toPlainString() : \
                        \"nf\")"
                    ),
                );
                self.emit(
                    Ty::Str,
                    format!(
                        "java.math.BigInteger.valueOf({a}).gcd(java.math.\
                        BigInteger.valueOf({b})).add(java.math.BigInteger.TEN.\
                        shiftLeft({i} & \
                        127)).mod(java.math.BigInteger.valueOf(1000003)).\
                        toString()"
                    ),
                );
            }
            31 => {
                let n = self.fresh("rnd");
                let seed = self.e(Ty::Long);
                self.line(&format!(
                    "java.util.Random {n} = new java.util.Random({seed});"
                ));
                self.emit(
                    Ty::Int,
                    format!("{n}.nextInt(1000) + {n}.nextInt()"),
                );
                self.emit(Ty::Long, format!("{n}.nextLong()"));
                self.emit(Ty::Double, format!("{n}.nextGaussian()"));
                let l = self.var_of(Ty::List, false);
                if let Some(l) = l {
                    self.line(&format!(
                        "java.util.Collections.shuffle({l}, {n});"
                    ));
                    self.emit(Ty::Str, format!("{l}.toString()"));
                }
            }
            32 => {
                let n = self.fresh("tm");
                self.line(&format!(
                    "java.util.TreeMap<String, Integer> {n} = \
                    new java.util.TreeMap<>();"
                ));
                for _ in 0..1 + self.r.below(6) {
                    let (k, v) = (self.e(Ty::Str), self.e(Ty::Int));
                    self.line(&format!("{n}.merge({k}, {v}, Integer::sum);"));
                }
                let k = self.e(Ty::Str);
                self.emit(
                    Ty::Str,
                    format!(
                        "{n}.toString() + {n}.firstKey() + \
                    {n}.headMap({k}).size()"
                    ),
                );
                let h = self.fresh("hm");
                self.line(&format!(
                    "java.util.HashMap<Integer, String> {h} = \
                    new java.util.HashMap<>();"
                ));
                self.line(&format!(
                    "for (int q = 0; q < 40; q++) {h}.put(q * {i}, \"v\" + q);"
                ));
                self.emit(
                    Ty::Str,
                    format!(
                        "{h}.get(3 * {i}) + {h}.size() + {h}.containsKey(7)"
                    ),
                );
            }
            33 => {
                let c = self.e(Ty::Bool);
                self.line(&format!(
                    "try (Res r1 = new Res(\"one\", false); Res r2 = new \
                        Res(\"two\", {c})) {{ acc({i}); if ({c}) throw new \
                        MyEx(\"body\", 1); }} catch (MyEx e) {{ p({l}, \
                        e.getMessage() + \" suppressed \" + \
                        e.getSuppressed().length); }}"
                ));
            }
            34 => {
                let j = self.e(Ty::Int);
                self.line(&format!(
                    "switch ((Expr) new Add(new Num({i}), new Neg(new \
                        Num({j})))) {{ case Add(Num(var ra), Neg(Num(var rb))) \
                        when ra > rb -> acc(ra - rb); case Add(var rl, var rr) \
                        -> acc(eval(rl) * 3 + eval(rr)); default -> acc(0); }}"
                ));
            }
            35 => {
                let st = self.e(Ty::Str);
                let n = self.fresh("u");
                self.line(&format!("String {n} = {st} + \"\\u00e9\\u4e2d\";"));
                self.emit(
                    Ty::Int,
                    format!(
                        "{n}.getBytes(java.nio.charset.StandardCharsets.UTF_8).\
                        length * 100 + \
                        {n}.getBytes(java.nio.charset.StandardCharsets.UTF_16).\
                        length + {n}.codePointCount(0, {n}.length())"
                    ),
                );
                self.emit(Ty::Str, format!(
                    "new String({n}.getBytes(java.nio.charset.StandardCharsets.\
                        ISO_8859_1), \
                        java.nio.charset.StandardCharsets.ISO_8859_1) + \
                        {n}.toUpperCase() + new StringBuilder({n}).reverse()"
                ));
                self.emit(
                    Ty::Bool,
                    format!(
                        "Character.isLetter({n}.charAt({n}.\
                    length() - 1)) && \
                    Character.isUpperCase(Character.toUpperCase({n}.\
                    codePointAt({n}.length() - 2)))"
                    ),
                );
            }
            36 => {
                let l = self.var_of(Ty::List, false);
                let n = self.fresh("sum");
                self.line(&format!("long {n} = 0;"));
                match l {
                    Some(l) => self.line(&format!(
                        "for (Integer q : {l}) {n} = {n} * 31 + q;"
                    )),
                    None => self
                        .line(&format!("for (int q : sA) {n} = {n} * 31 + q;")),
                }
                self.emit(Ty::Long, n);
            }
            _ => {
                let n = self.fresh("ix");
                if let Some(a) = self.var_of(Ty::IntArr, false) {
                    self.line(&format!(
                        "int {n} = ({i} & 0x7fffffff) % {a}.length;"
                    ));
                    let x = self.e(Ty::Int);
                    self.line(&format!(
                        "{a}[{n}] <<= {x}; {a}[{n}]++; {a}[{n}] \
                        = {a}[{n}]++ + ++{a}[{n}];"
                    ));
                    self.emit(Ty::Int, format!("{a}[{n}]"));
                } else {
                    self.emit(
                        Ty::Long,
                        format!(
                            "(Long.MIN_VALUE / (-1L)) + \
                        (Integer.MIN_VALUE % (-1)) + Math.floorMod({i}, -7)"
                        ),
                    );
                }
            }
        }
    }

    fn lambda(&mut self) {
        let x = self.fresh("x");
        let y = self.fresh("y");
        let f = self.fresh("f");
        // The body sees only its parameters (no captured locals).
        let saved = std::mem::take(&mut self.vars);
        self.vars.push(Var {
            name: x.clone(),
            ty: Ty::Int,
            fixed: true,
        });
        self.vars.push(Var {
            name: y.clone(),
            ty: Ty::Int,
            fixed: true,
        });
        let body = self.e(Ty::Int);
        self.vars = saved;
        self.line(&format!(
            "java.util.function.IntBinaryOperator {f} = ({x}, {y}) -> {body};"
        ));
        let a = self.e(Ty::Int);
        let b = self.e(Ty::Int);
        if self.r.one_in(3) {
            let n = 1 + self.r.below(6);
            let cap = self.fresh("cap");
            self.line(&format!("final int {cap} = {a};"));
            self.line(&format!(
                "acc(java.util.stream.IntStream.range(0, {n}).map(v -> \
                    {f}.applyAsInt(v, {cap})).sum());"
            ));
        } else {
            self.line(&format!("acc({f}.applyAsInt({a}, {b}));"));
        }
    }
}

fn program(seed: u64) -> String {
    let mut g = Gen {
        r: Rng::new(seed),
        vars: Vec::new(),
        id: 0,
        depth: 0,
        callable: 0,
        helpers: Vec::new(),
        out: String::new(),
        ind: 1,
        loops: Vec::new(),
        nest: 0,
        printed: 0,
        method: String::new(),
        in_class: false,
        small: false,
    };
    let name = format!("P{seed}");
    // Inner classes need an instance: `new P()` in the generated code.
    let mut o = String::new();
    let _ = writeln!(o, "// Generated by cgen, seed {seed}.");
    let _ = writeln!(o, "public class {name} {{");
    // The classes: their methods see a parameter and the fields.
    g.in_class = true;
    let class_expr = |g: &mut Gen, names: &[&str]| -> String {
        g.vars = names
            .iter()
            .map(|n| Var {
                name: n.to_string(),
                ty: Ty::Int,
                fixed: true,
            })
            .collect();
        let e = g.e(Ty::Int);
        g.vars.clear();
        e
    };
    let twice = class_expr(&mut g, &[]);
    let base_area = class_expr(&mut g, &["f"]);
    let a_m = class_expr(&mut g, &["x", "f", "h"]);
    let b_m = class_expr(&mut g, &["x", "f", "h"]);
    let c_m = class_expr(&mut g, &["x", "f"]);
    let k1 = g.r.below(1000);
    let k2 = g.r.below(64);
    let k3 = g.r.below(50);
    let k4 = g.r.below(1000);
    let k5 = g.r.below(20);
    g.in_class = false;
    let _ = write!(
        o,
        "    interface Shape {{ int area(); default int twice() {{ return \
            area() * 2 + {twice}; }} }}
    static abstract class Base implements Shape {{
        int f;
        Base(int f) {{ this.f = f; }}
        abstract int m(int x);
        public int area() {{ return {base_area}; }}
        public String toString() {{ return getClass().getSimpleName() + \"(\" \
            + f + \")\"; }}
    }}
    static class A extends Base {{
        int h;
        A(int f) {{ super(f); h = f ^ {k1}; }}
        int m(int x) {{ return {a_m}; }}
    }}
    static class B extends A {{
        B(int f) {{ super(f + {k2}); }}
        int m(int x) {{ return super.m(x) - ({b_m}); }}
        public int area() {{ return h; }}
    }}
    static class C extends Base {{
        C(int f) {{ super(f); }}
        int m(int x) {{ return {c_m}; }}
        public String toString() {{ return \"C\" + f; }}
    }}
    static class MyEx extends RuntimeException {{
        final int code;
        MyEx(String m, int code) {{ super(m); this.code = code; }}
    }}
    static long check;
    static void acc(long v) {{ check = check * 31 + v; }}
    static void p(String k, long v) {{ acc(v); System.out.println(k + \" \" + \
        v); }}
    static void p(String k, double v) {{ acc(Double.doubleToLongBits(v)); \
        System.out.println(k + \" \" + v); }}
    static void p(String k, boolean v) {{ acc(v ? 1 : 0); System.out.println(k \
        + \" \" + v); }}
    static void p(String k, String v) {{ acc(v.hashCode()); \
        System.out.println(k + \" \" + esc(v)); }}
    // Characters outside ASCII printed as backslash-u and hex, so the
    // output does not depend on the platform's encoding.
    static String esc(String v) {{
        StringBuilder b = new StringBuilder();
        for (int i = 0; i < v.length(); i++) {{
            char c = v.charAt(i);
            if (c >= 32 && c < 127) b.append(c); else \
                b.append(\"\\\\u\").append(Integer.toHexString(c));
        }}
        return b.toString();
    }}
    static long rec(int n, long a) {{ return n <= 0 ? a : rec(n - 1, a * 3 + \
        n); }}
    enum Color {{ RED, GREEN, BLUE; int code() {{ return ordinal() * {k3} + \
        name().length(); }} }}
    record Pt(int x, long y, String s) {{}}
    sealed interface Expr permits Num, Add, Neg {{}}
    record Num(int v) implements Expr {{}}
    record Add(Expr l, Expr r) implements Expr {{}}
    record Neg(Expr e) implements Expr {{}}
    static int eval(Expr e) {{
        return switch (e) {{
            case Num n when n.v() < 0 -> n.v() - 1;
            case Num n -> n.v();
            case Add a -> eval(a.l()) + eval(a.r());
            case Neg n -> -eval(n.e());
        }};
    }}
    static class Init1 {{ static int v; static {{ v = {k4}; \
        System.out.println(\"init Init1\"); }} }}
    static class Init2 extends Init1 {{ static int w = v * 2 + {k5}; static {{ \
        System.out.println(\"init Init2\"); }} }}
    static class Bad {{ static int zero; static int v = 1 / zero; }}
    static int deep(int n) {{ return n == 0 ? 0 : 1 + deep(n - 1); }}
    static int inf(int n) {{ return inf(n + 1) + 1; }}
    static int fin(int x) {{
        try {{ if (x > 0) return x; throw new MyEx(\"fin\", x); }}
        catch (MyEx e) {{ return -1; }}
        finally {{ acc(x); }}
    }}
    @SuppressWarnings(\"finally\")
    static int finOverride(int x) {{ try {{ return x; }} finally {{ if (x > \
        {k5}) return x * 2; }} }}
    interface Named {{ default String name() {{ return \"Named\"; }} }}
    interface Titled {{ default String name() {{ return \"Titled\"; }} }}
    static class Both implements Named, Titled {{
        public String name() {{ return Named.super.name() + \"+\" + \
            Titled.super.name(); }}
    }}
    static int varargs(int... xs) {{ int s = xs.length; for (int x : xs) s = s \
        * 7 + x; return s; }}
    static class Ver implements Comparable<Ver> {{
        final int a;
        Ver(int a) {{ this.a = a; }}
        public int compareTo(Ver o) {{ return Integer.compare(a % 7, o.a % 7); \
            }}
        public String toString() {{ return \"V\" + a; }}
    }}
    private int field = {k3};
    private static int secret(int x) {{ return x * 3 + {k5}; }}
    class Inner {{
        private final int k;
        Inner(int k) {{ this.k = k; }}
        int get() {{ return field * 31 + k + secret(k); }}
        private static int twice(int x) {{ return 2 * x; }}
    }}
    static class Res implements AutoCloseable {{
        final String n; final boolean fail;
        Res(String n, boolean fail) {{ this.n = n; this.fail = fail; }}
        public void close() {{ System.out.println(\"close \" + n); if (fail) \
            throw new MyEx(\"close \" + n, 2); }}
    }}
"
    );
    let si = g.int_lit();
    let sl = g.long_lit();
    let ss = g.str_lit();
    let sa: Vec<String> = (0..1 + g.r.below(6)).map(|_| g.int_lit()).collect();
    let so = g.r.pick(&["A", "B", "C"]).to_string();
    let _ = writeln!(o, "    static int sI = {si};");
    let _ = writeln!(o, "    static long sL = {sl};");
    let _ = writeln!(o, "    static String sS = {ss};");
    let _ = writeln!(o, "    static int[] sA = {{{}}};", sa.join(", "));
    let _ = writeln!(o, "    static Base sO = new {so}({});", g.r.below(100));
    // Helpers: each may call the ones before it.
    let nh = 2 + g.r.below(5);
    for h in 0..nh {
        let ret = *g.r.pick(&[
            Ty::Int,
            Ty::Int,
            Ty::Long,
            Ty::Double,
            Ty::Str,
            Ty::Bool,
        ]);
        let params: Vec<Ty> = (0..1 + g.r.below(3))
            .map(|_| {
                *g.r.pick(&[
                    Ty::Int,
                    Ty::Long,
                    Ty::Double,
                    Ty::Str,
                    Ty::Base,
                    Ty::IntArr,
                ])
            })
            .collect();
        let hname = format!("h{h}");
        g.vars.clear();
        let mut ps = Vec::new();
        for (i, &t) in params.iter().enumerate() {
            let n = format!("a{i}");
            ps.push(format!("{} {n}", t.java()));
            g.vars.push(Var {
                name: n,
                ty: t,
                fixed: false,
            });
        }
        g.callable = h;
        g.method = hname.clone();
        g.printed = 0;
        g.out.clear();
        g.ind = 1;
        g.small = true;
        let n = g.r.below(4);
        g.block(n);
        g.small = false;
        g.ind = 2;
        let r = g.e(ret);
        g.line(&format!("return {r};"));
        let _ = writeln!(
            o,
            "    static {} {hname}({}) {{",
            ret.java(),
            ps.join(", ")
        );
        o.push_str(&g.out);
        let _ = writeln!(o, "    }}");
        g.helpers.push(Helper {
            name: hname,
            params,
            ret,
        });
    }
    g.callable = nh;
    let nb = 4 + g.r.below(8);
    for b in 0..nb {
        g.vars.clear();
        g.method = format!("b{b}");
        g.printed = 0;
        g.out.clear();
        g.ind = 1;
        let n = 4 + g.r.below(10);
        g.block(n);
        let _ = writeln!(o, "    static void b{b}() {{");
        o.push_str(&g.out);
        let _ = writeln!(o, "    }}");
    }
    let _ = writeln!(o, "    public static void main(String[] args) {{");
    for b in 0..nb {
        let _ = writeln!(
            o,
            "        try {{ b{b}(); }} catch (Throwable t) {{ \
                System.out.println(\"b{b} threw \" + esc(t.toString())); }}"
        );
    }
    let _ = writeln!(o, "        System.out.println(\"check \" + check);");
    warm(&mut o, &g.helpers);
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "}}");
    o.replace("@SELF@", &name)
        .replace("new P()", &format!("new {name}()"))
}

/// Chapter 19, for the JIT: after the blocks, every helper is called 250
/// times with arguments that change each time, more than the 200 calls
/// after which `-Xjit` compiles a method (HotSpot's Tier3 threshold), so
/// the default mode too runs generated code compiled, switching over in
/// the middle of the loop. What the helpers print is thrown away; their
/// results and exceptions go into the checksum. No random numbers are
/// drawn, so a seed's program is the same as before up to here.
fn warm(o: &mut String, helpers: &[Helper]) {
    if helpers.is_empty() {
        return;
    }
    let _ = writeln!(o, "        java.io.PrintStream out = System.out;");
    let _ = writeln!(
        o,
        "        System.setOut(new java.io.PrintStream(\
            java.io.OutputStream.nullOutputStream()));"
    );
    let _ = writeln!(o, "        for (int w = 0; w < 250; w++) {{");
    for h in helpers {
        let args: Vec<&str> = h
            .params
            .iter()
            .map(|t| match t {
                Ty::Int => "(w * 7 - 900)",
                Ty::Long => "(((long) w << 33) - w)",
                Ty::Double => "(w * 0.5 - 60.25)",
                Ty::Str => "(\"w\" + w)",
                Ty::Base => "(w % 50 == 49 ? null : sO)",
                Ty::IntArr => "(w % 3 == 0 ? sA : new int[w % 7])",
                _ => "null",
            })
            .collect();
        let call = format!("{}({})", h.name, args.join(", "));
        let fold = match h.ret {
            Ty::Double => format!("Double.doubleToLongBits({call})"),
            Ty::Bool => format!("({call} ? 1 : 0)"),
            Ty::Str => format!("java.util.Objects.hashCode({call})"),
            _ => call,
        };
        let _ = writeln!(
            o,
            "            try {{ acc({fold}); }} catch (Throwable t) {{ \
                acc(t.getClass().getName().hashCode()); }}"
        );
    }
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "        System.setOut(out);");
    let _ = writeln!(o, "        System.out.println(\"warm \" + check);");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(first), Some(count), Some(dir)) = (
        args.first().and_then(|s| s.parse::<u64>().ok()),
        args.get(1).and_then(|s| s.parse::<u64>().ok()),
        args.get(2),
    ) else {
        eprintln!("usage: cgen FIRST COUNT DIR");
        std::process::exit(2);
    };
    if let Err(e) = std::fs::create_dir_all(dir) {
        eprintln!("cgen: {dir}: {e}");
        std::process::exit(1);
    }
    for seed in first..first + count {
        let f = format!("{dir}/P{seed}.java");
        if let Err(e) = std::fs::write(&f, program(seed)) {
            eprintln!("cgen: {f}: {e}");
            std::process::exit(1);
        }
    }
}

//! Functions compiled code calls for what a template does not inline:
//! the slow paths of the float-to-int conversions and the float
//! remainders. Each takes and returns what the System V ABI puts in
//! registers (floats in xmm0 and xmm1, the result in rax or xmm0), and
//! returns a whole slot, upper half included: a function returning an
//! i32 leaves the upper half of rax undefined (psABI 3.2.3).

/// JVMS 6.5 f2i: NaN is 0, out of range saturates. Rust's `as` does
/// exactly that (since Rust 1.45); `cvttss2si` does not (it gives
/// 0x80000000 for both), which is why the template calls here when it
/// sees that value.
pub extern "sysv64" fn f2i(x: f32) -> u64 {
    u64::from(x as i32 as u32)
}

/// JVMS 6.5 d2i.
pub extern "sysv64" fn d2i(x: f64) -> u64 {
    u64::from(x as i32 as u32)
}

/// JVMS 6.5 f2l.
pub extern "sysv64" fn f2l(x: f32) -> u64 {
    x as i64 as u64
}

/// JVMS 6.5 d2l.
pub extern "sysv64" fn d2l(x: f64) -> u64 {
    x as i64 as u64
}

/// JVMS 6.5 frem: truncating, like C's fmod, which SSE has no
/// instruction for.
pub extern "sysv64" fn frem(a: f32, b: f32) -> f32 {
    a % b
}

/// JVMS 6.5 drem.
pub extern "sysv64" fn drem(a: f64, b: f64) -> f64 {
    a % b
}

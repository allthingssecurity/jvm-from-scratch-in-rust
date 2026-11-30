//! Java's arithmetic, one function per rule of JVMS 6.5 that Rust's own
//! operators do not already give us. The interpreter calls these; the
//! tests below check each rule on its corner cases.
use crate::abort::{Abort, division_by_zero};

/// JVMS 6.5 idiv: rounds toward zero; MIN_VALUE / -1 overflows to
/// MIN_VALUE "despite the overflow, no exception is thrown"; a zero
/// divisor throws ArithmeticException. Plain `/` would panic on both.
#[inline]
pub fn idiv(a: i32, b: i32) -> Result<i32, Abort> {
    if b == 0 {
        return Err(division_by_zero());
    }
    Ok(a.wrapping_div(b))
}

/// JVMS 6.5 irem: a - (a / b) * b, so MIN_VALUE % -1 is 0.
#[inline]
pub fn irem(a: i32, b: i32) -> Result<i32, Abort> {
    if b == 0 {
        return Err(division_by_zero());
    }
    Ok(a.wrapping_rem(b))
}

#[inline]
pub fn ldiv(a: i64, b: i64) -> Result<i64, Abort> {
    if b == 0 {
        return Err(division_by_zero());
    }
    Ok(a.wrapping_div(b))
}

#[inline]
pub fn lrem(a: i64, b: i64) -> Result<i64, Abort> {
    if b == 0 {
        return Err(division_by_zero());
    }
    Ok(a.wrapping_rem(b))
}

/// JVMS 6.5 ishl, ishr, iushr: only the low 5 bits of the count are used
/// (`wrapping_shl` masks the same way); long shifts use the low 6 bits.
#[inline]
pub fn ishl(a: i32, n: i32) -> i32 {
    a.wrapping_shl(n as u32)
}

#[inline]
pub fn ishr(a: i32, n: i32) -> i32 {
    a.wrapping_shr(n as u32)
}

/// Logical shift: shift the bits as unsigned, so zeros come in at the top.
#[inline]
pub fn iushr(a: i32, n: i32) -> i32 {
    (a as u32).wrapping_shr(n as u32) as i32
}

#[inline]
pub fn lshl(a: i64, n: i32) -> i64 {
    a.wrapping_shl(n as u32)
}

#[inline]
pub fn lshr(a: i64, n: i32) -> i64 {
    a.wrapping_shr(n as u32)
}

#[inline]
pub fn lushr(a: i64, n: i32) -> i64 {
    (a as u64).wrapping_shr(n as u32) as i64
}

/// JVMS 6.5 lcmp: 1, 0 or -1.
#[inline]
pub fn lcmp(a: i64, b: i64) -> i32 {
    a.cmp(&b) as i32
}

/// JVMS 6.5 fcmpl and fcmpg: 1, 0 or -1, and if either value is NaN,
/// -1 for fcmpl and 1 for fcmpg (`nan`). +0.0 and -0.0 are equal.
#[inline]
pub fn fcmp(a: f32, b: f32, nan: i32) -> i32 {
    if a > b {
        1
    } else if a == b {
        0
    } else if a < b {
        -1
    } else {
        nan
    }
}

/// JVMS 6.5 dcmpl and dcmpg: the same rules for doubles.
#[inline]
pub fn dcmp(a: f64, b: f64, nan: i32) -> i32 {
    if a > b {
        1
    } else if a == b {
        0
    } else if a < b {
        -1
    } else {
        nan
    }
}

/// JVMS 6.5 d2i (and f2i, d2l, f2l below): NaN becomes 0, other values
/// round toward zero, and values out of range become the smallest or
/// largest int. Rust's `as` from a float to an integer is defined to do
/// exactly that (since Rust 1.45); in C the same cast is undefined.
#[inline]
pub fn d2i(x: f64) -> i32 {
    x as i32
}

#[inline]
pub fn d2l(x: f64) -> i64 {
    x as i64
}

#[inline]
pub fn f2i(x: f32) -> i32 {
    x as i32
}

#[inline]
pub fn f2l(x: f32) -> i64 {
    x as i64
}

/// JVMS 6.5 i2b, i2c, i2s: truncate, then sign-extend (byte, short) or
/// zero-extend (char) back to an int.
#[inline]
pub fn i2b(x: i32) -> i32 {
    i32::from(x as i8)
}

#[inline]
pub fn i2c(x: i32) -> i32 {
    i32::from(x as u16)
}

#[inline]
pub fn i2s(x: i32) -> i32 {
    i32::from(x as i16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idiv_rounds_toward_zero_and_overflows_quietly() {
        assert_eq!(idiv(7, 2), Ok(3));
        assert_eq!(idiv(-7, 2), Ok(-3));
        assert_eq!(idiv(i32::MIN, -1), Ok(i32::MIN));
        assert_eq!(ldiv(i64::MIN, -1), Ok(i64::MIN));
    }

    #[test]
    fn irem_takes_the_sign_of_the_dividend() {
        assert_eq!(irem(-7, 2), Ok(-1));
        assert_eq!(irem(7, -2), Ok(1));
        assert_eq!(irem(i32::MIN, -1), Ok(0));
        assert_eq!(lrem(i64::MIN, -1), Ok(0));
    }

    #[test]
    fn zero_divisors_are_arithmetic_exceptions() {
        for e in [
            idiv(1, 0).unwrap_err(),
            irem(1, 0).unwrap_err(),
            ldiv(1, 0).unwrap_err(),
            lrem(1, 0).unwrap_err(),
        ] {
            assert_eq!(
                e.exception_class(),
                Some("java.lang.ArithmeticException")
            );
            assert_eq!(
                e.to_string(),
                "java.lang.ArithmeticException: / by zero"
            );
        }
    }

    #[test]
    fn shift_counts_are_masked() {
        assert_eq!(ishl(1, 33), 2); // 33 & 31 = 1
        assert_eq!(ishl(1, -1), i32::MIN); // -1 & 31 = 31
        assert_eq!(ishr(-16, 2), -4);
        assert_eq!(iushr(-16, 28), 15);
        assert_eq!(iushr(-1, 32), -1); // a shift by 32 is a shift by 0
        assert_eq!(lshl(1, 65), 2); // 65 & 63 = 1
        assert_eq!(lushr(-1, 63), 1);
        assert_eq!(lshr(i64::MIN, 63), -1);
    }

    #[test]
    fn float_compares_and_nan() {
        let nan = f32::NAN;
        assert_eq!(fcmp(nan, 1.0, -1), -1); // fcmpl
        assert_eq!(fcmp(nan, 1.0, 1), 1); // fcmpg
        assert_eq!(fcmp(nan, nan, 1), 1);
        assert_eq!(fcmp(0.0, -0.0, -1), 0);
        assert_eq!(dcmp(f64::NAN, 0.0, -1), -1);
        assert_eq!(dcmp(f64::NEG_INFINITY, f64::MIN, 1), -1);
        assert_eq!(lcmp(i64::MIN, i64::MAX), -1);
    }

    #[test]
    fn float_to_int_saturates_and_nan_is_zero() {
        assert_eq!(d2i(f64::NAN), 0);
        assert_eq!(d2i(1e10), i32::MAX);
        assert_eq!(d2i(-1e10), i32::MIN);
        assert_eq!(d2i(-2.9), -2);
        assert_eq!(f2i(f32::INFINITY), i32::MAX);
        assert_eq!(f2l(f32::NEG_INFINITY), i64::MIN);
        assert_eq!(d2l(9.3e18), i64::MAX);
        assert_eq!(d2l(f64::NAN), 0);
    }

    #[test]
    fn narrowing_int_conversions() {
        assert_eq!(i2b(200), -56);
        assert_eq!(i2c(-1), 65535);
        assert_eq!(i2s(40000), -25536);
    }
}

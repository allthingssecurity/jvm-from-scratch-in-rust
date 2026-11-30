//! Text the way Java prints it: Float.toString and Double.toString, and
//! the escapes javap applies to strings and names. cjavap prints constants
//! with it; the VM's printing stand-in (chapter 4) prints numbers with it.

/// Double.toString (JDK 19 and later): the shortest decimal that reads
/// back as `x`, but at least two digits; plain between 10^-3 and 10^7,
/// computerized scientific notation (`1.0E10`) outside.
pub fn double(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    let sign = if x.is_sign_negative() { "-" } else { "" };
    if x.is_infinite() {
        return format!("{sign}Infinity");
    }
    if x == 0.0 {
        return format!("{sign}0.0");
    }
    let (digits, exp) = shortest(format!("{:e}", x.abs()), x.abs(), |s| {
        s.parse::<f64>().ok() == Some(x.abs())
    });
    format!("{sign}{}", layout(&digits, exp))
}

/// Float.toString, the same rules for a float.
pub fn float(x: f32) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    let sign = if x.is_sign_negative() { "-" } else { "" };
    if x.is_infinite() {
        return format!("{sign}Infinity");
    }
    if x == 0.0 {
        return format!("{sign}0.0");
    }
    let (digits, exp) =
        shortest(format!("{:e}", x.abs()), f64::from(x.abs()), |s| {
            s.parse::<f32>().ok() == Some(x.abs())
        });
    format!("{sign}{}", layout(&digits, exp))
}

/// Digits and decimal exponent of the shortest form, from Rust's own
/// shortest `{:e}` output. When that has one digit, Java prints two: the
/// two-digit decimal that still reads back and is nearest the exact
/// value (so Double.MIN_VALUE is 4.9E-324, not 5.0E-324).
fn shortest(
    e: String,
    exact: f64,
    reads_back: impl Fn(&str) -> bool,
) -> (Vec<u8>, i32) {
    let (mant, exp) = e.split_once('e').unwrap_or((&e, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits: Vec<u8> = mant.bytes().filter(u8::is_ascii_digit).collect();
    if digits.len() != 1 {
        return (digits, exp);
    }
    // The exact value to 30 digits, scaled to an integer.
    let precise = format!("{exact:.29e}");
    let (pm, pe) = precise.split_once('e').unwrap_or((&precise, "0"));
    let pe: i32 = pe.parse().unwrap_or(0);
    let p: u128 = pm.replace('.', "").parse().unwrap_or(0);
    let d = i32::from(digits[0] - b'0');
    let mut best: Option<(u128, i32)> = None;
    for m in (10 * d - 9).max(10)..=(10 * d + 9).min(99) {
        if !reads_back(&format!("{m}e{}", exp - 1)) {
            continue;
        }
        // m * 10^(exp-1) against p * 10^(pe-29), both scaled by 10^-(pe-29).
        let shift = exp - 1 - (pe - 29);
        let Ok(shift) = u32::try_from(shift) else {
            continue;
        };
        let c = (m as u128).saturating_mul(10u128.saturating_pow(shift));
        let dist = c.abs_diff(p);
        if best.is_none_or(|(bd, _)| dist < bd) {
            best = Some((dist, m));
        }
    }
    match best {
        Some((_, m)) => {
            (vec![b'0' + (m / 10) as u8, b'0' + (m % 10) as u8], exp)
        }
        None => (digits, exp),
    }
}

/// Places the decimal point as Java does.
fn layout(digits: &[u8], exp: i32) -> String {
    let mut d: Vec<u8> = digits.to_vec();
    while d.len() > 1 && d.last() == Some(&b'0') {
        d.pop();
    }
    let s = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    if (-3..7).contains(&exp) {
        if exp >= 0 {
            let int_len = exp as usize + 1;
            while d.len() < int_len {
                d.push(b'0');
            }
            let (int, frac) = d.split_at(int_len);
            let frac = if frac.is_empty() { "0".into() } else { s(frac) };
            format!("{}.{frac}", s(int))
        } else {
            let zeros = "0".repeat((-exp - 1) as usize);
            format!("0.{zeros}{}", s(&d))
        }
    } else {
        let (first, rest) = d.split_at(1);
        let rest = if rest.is_empty() { "0".into() } else { s(rest) };
        format!("{}.{rest}E{exp}", s(first))
    }
}

/// Characters of a Java string, with a surrogate that has no partner
/// replaced by '?', as Java's UTF-8 encoder writes it on output.
pub fn chars(units: &[u16]) -> impl Iterator<Item = char> + '_ {
    char::decode_utf16(units.iter().copied()).map(|c| c.unwrap_or('?'))
}

/// javap's escapes for a Utf8 constant (ConstantWriter.visitUtf8).
pub fn utf8(units: &[u16]) -> String {
    let mut s = String::new();
    for c in chars(units) {
        match c {
            '\t' => s.push_str("\\t"),
            '\n' => s.push_str("\\n"),
            '\r' => s.push_str("\\r"),
            '\u{8}' => s.push_str("\\b"),
            '\u{c}' => s.push_str("\\f"),
            '"' => s.push_str("\\\""),
            '\'' => s.push_str("\\'"),
            '\\' => s.push_str("\\\\"),
            c if c.is_control() => s.push_str(&format!("\\u{:04x}", c as u32)),
            c => s.push(c),
        }
    }
    s
}

/// javap's checkName: a name that is not a valid binary name (`<init>`,
/// an array class `[I`) is printed in quotes.
pub fn check_name(name: &str) -> String {
    if name.is_empty() {
        return "\"\"".into();
    }
    let mut prev = '/';
    for c in name.chars() {
        if (prev == '/' && !is_identifier_start(c))
            || (c != '/' && !is_identifier_part(c))
        {
            return format!("\"{}\"", add_escapes(name));
        }
        prev = c;
    }
    name.to_string()
}

fn add_escapes(name: &str) -> String {
    let mut s = String::new();
    for c in name.chars() {
        match c {
            '\\' => s.push_str("\\\\"),
            '"' => s.push_str("\\\""),
            '\n' => s.push_str("\\n"),
            '\t' => s.push_str("\\t"),
            c => s.push(c),
        }
    }
    s
}

/// Character.isJavaIdentifierStart, exact for ASCII; beyond ASCII, Rust's
/// alphabetic property stands in for Java's letter categories.
fn is_identifier_start(c: char) -> bool {
    c.is_ascii_alphabetic()
        || c == '$'
        || c == '_'
        || (!c.is_ascii() && c.is_alphabetic())
}

fn is_identifier_part(c: char) -> bool {
    is_identifier_start(c)
        || c.is_ascii_digit()
        || (!c.is_ascii() && c.is_alphanumeric())
        || matches!(c as u32, 0..=8 | 0x0e..=0x1b | 0x7f..=0x9f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubles_like_java() {
        let cases = [
            (1.0, "1.0"),
            (0.1, "0.1"),
            (100.0, "100.0"),
            (1.0e7, "1.0E7"),
            (9999999.0, "9999999.0"),
            (0.001, "0.001"),
            (1.0e-4, "1.0E-4"),
            (f64::MAX, "1.7976931348623157E308"),
            (f64::MIN_POSITIVE, "2.2250738585072014E-308"),
            (4.9e-324, "4.9E-324"),
            (-2.5, "-2.5"),
            (std::f64::consts::PI, "3.141592653589793"),
            (1.0e23, "1.0E23"),
        ];
        for (x, want) in cases {
            assert_eq!(double(x), want, "{x:e}");
        }
        assert_eq!(double(-0.0), "-0.0");
        assert_eq!(double(f64::NAN), "NaN");
    }

    #[test]
    fn floats_like_java() {
        assert_eq!(float(1.4e-45), "1.4E-45");
        assert_eq!(float(f32::MAX), "3.4028235E38");
        assert_eq!(float(0.1), "0.1");
    }

    #[test]
    fn names() {
        assert_eq!(check_name("java/lang/Object"), "java/lang/Object");
        assert_eq!(check_name("<init>"), "\"<init>\"");
        assert_eq!(check_name("[I"), "\"[I\"");
        assert_eq!(check_name("lambda$main$0"), "lambda$main$0");
    }
}

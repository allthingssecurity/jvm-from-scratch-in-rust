//! cjavap, cortado's javap. It parses each class file named on the command
//! line with the classfile crate and prints it in the format of
//! `javap -v -p`, so the two outputs can be compared line by line.
#![forbid(unsafe_code)]
mod attrs;
mod jfmt;
mod out;
mod print;
mod sha256;
mod signature;

use classfile::{Attribute, ClassFile};
use std::io::Write;
use std::process::ExitCode;
use std::time::UNIX_EPOCH;

/// javap -v's first lines: where the file is, its date and size, its
/// SHA-256, and the source file it was compiled from.
fn header(j: &mut print::Javap, path: &str, bytes: &[u8]) {
    let o = &mut j.out;
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.into());
    o.line(&format!("Classfile {}", abs.display()));
    o.indent(1);
    let modified = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    if let Some(d) = modified {
        let date = date(d.as_secs() as i64);
        o.line(&format!("Last modified {date}; size {} bytes", bytes.len()));
    }
    o.line(&format!("SHA-256 checksum {}", sha256::hex(bytes)));
    let source = j.cf.attributes.iter().find_map(|a| match a {
        Attribute::SourceFile(i) => j.cf.pool.utf8(*i),
        _ => None,
    });
    if let Some(s) = source {
        j.out.line(&format!("Compiled from \"{s}\""));
    }
    j.out.indent(-1);
}

/// "Nov 30, 2026", Java's default medium date in English, in UTC (the
/// lab VMs' time zone). Days to civil date: Howard Hinnant's algorithm.
fn date(secs: i64) -> String {
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct",
        "Nov", "Dec",
    ];
    let m = MONTHS.get((month - 1) as usize).unwrap_or(&"???");
    format!("{m} {day}, {year}")
}

/// A file that cannot be read and a file that is not a class file are
/// reported the same way: one line naming the file and the reason.
fn load(path: &str) -> Result<(Vec<u8>, ClassFile), String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let class = ClassFile::parse(&bytes).map_err(|e| e.to_string())?;
    Ok((bytes, class))
}

fn main() -> ExitCode {
    let mut status = ExitCode::SUCCESS;
    let stdout = std::io::stdout();
    let mut w = std::io::BufWriter::new(stdout.lock());
    // -v and -p are accepted for javap's sake; cjavap always prints all.
    let files = std::env::args().skip(1).filter(|a| a != "-v" && a != "-p");
    for path in files {
        let parsed = load(&path);
        match parsed {
            Ok((bytes, cf)) => {
                let mut j = print::Javap::new(&cf);
                header(&mut j, &path, &bytes);
                j.class();
                if w.write_all(j.out.take().as_bytes()).is_err() {
                    return ExitCode::FAILURE;
                }
            }
            Err(e) => {
                let _ = w.flush();
                eprintln!("cjavap: {path}: {e}");
                status = ExitCode::FAILURE;
            }
        }
    }
    let _ = w.flush();
    status
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates() {
        assert_eq!(super::date(0), "Jan 1, 1970");
        assert_eq!(super::date(1_796_083_200), "Dec 1, 2026");
        assert_eq!(super::date(951_782_400), "Feb 29, 2000");
    }
}

//! cjavap, cortado's javap. In chapter 2 it prints the header of each
//! class file named on the command line; chapter 3 prints everything.
use std::process::ExitCode;

/// A file that cannot be read and a file that is not a class file are
/// reported the same way: one line naming the file.
fn header(path: &str) -> Result<classfile::Header, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    classfile::read_header(&bytes).map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    let mut status = ExitCode::SUCCESS;
    for path in std::env::args().skip(1) {
        match header(&path) {
            Ok(h) => {
                println!("Classfile {path}");
                println!("  magic: 0x{:08x}", h.magic);
                println!("  minor version: {}", h.minor);
                let release = classfile::java_release(h.major)
                    .unwrap_or_else(|| "unknown release".to_string());
                println!("  major version: {} ({release})", h.major);
            }
            Err(e) => {
                eprintln!("cjavap: {path}: {e}");
                status = ExitCode::FAILURE;
            }
        }
    }
    status
}

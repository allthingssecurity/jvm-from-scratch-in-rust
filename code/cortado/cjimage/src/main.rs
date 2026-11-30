//! cjimage, cortado's counterpart of the JDK's `jimage` tool, on the
//! jimage crate: `info` and `list` print what `jimage info` and `jimage
//! list` print, so the two can be diffed; `get` writes one resource's
//! bytes to standard output.
#![forbid(unsafe_code)]
use jimage::Image;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: cjimage info FILE | list FILE | get FILE NAME";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (cmd, file) = match args.as_slice() {
        [c, f] | [c, f, _] => (c.as_str(), f.as_str()),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    let image = match Image::open(Path::new(file)) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("cjimage: {file}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = match (cmd, args.get(2)) {
        ("info", None) => {
            info(&image);
            Ok(())
        }
        ("list", None) => list(&image, file),
        ("get", Some(name)) => get(&image, name),
        _ => Err(USAGE.to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("cjimage: {e}");
            ExitCode::FAILURE
        }
    }
}

/// JImageTask.info.
fn info(image: &Image) {
    let h = &image.header;
    let t = u64::from(h.table_length);
    println!(" Major Version:  {}", h.major);
    println!(" Minor Version:  {}", h.minor);
    println!(" Flags:          {:x}", h.flags);
    println!(" Resource Count: {}", h.resource_count);
    println!(" Table Length:   {}", h.table_length);
    println!(" Offsets Size:   {}", 4 * t);
    println!(" Redirects Size: {}", 4 * t);
    println!(" Locations Size: {}", h.locations_size);
    println!(" Strings Size:   {}", h.strings_size);
    println!(" Index Size:     {}", h.index_size());
}

/// JImageTask.list: every resource but the /packages and /modules
/// entries (the package and module maps of the jrt file system), sorted
/// as Java sorts strings, by UTF-16 unit, under a line per module.
fn list(image: &Image, file: &str) -> Result<(), String> {
    let mut names: Vec<String> = image
        .entries()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(n, _)| n)
        .filter(|n| !n.starts_with("/packages") && !n.starts_with("/modules"))
        .collect();
    names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    let out = std::io::stdout();
    let mut w = std::io::BufWriter::new(out.lock());
    let mut module = "";
    let mut text = format!("jimage: {file}\n");
    for n in &names {
        // "/java.base/java/lang/Object.class": module, then the rest.
        let (m, rest) = match n.get(1..).and_then(|s| s.split_once('/')) {
            Some((m, rest)) if !rest.is_empty() => (m, rest),
            _ => ("<unknown>", n.as_str()),
        };
        if m != module {
            text += &format!("\nModule: {m}\n");
            module = m;
        }
        text += &format!("    {rest}\n");
    }
    w.write_all(text.as_bytes()).map_err(|e| e.to_string())
}

fn get(image: &Image, name: &str) -> Result<(), String> {
    let l = image
        .find(name)
        .map_err(|e| e.to_string())?
        .ok_or(format!("{name}: not found"))?;
    let bytes = image.resource(&l).map_err(|e| e.to_string())?;
    std::io::stdout()
        .write_all(&bytes)
        .map_err(|e| e.to_string())
}

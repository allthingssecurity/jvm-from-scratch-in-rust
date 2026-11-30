//! cortado, the launcher: `cortado [-cp DIR:DIR] [-Xmx64m]
//! [-Xtrace:class,call,layout,heap,vtable,nest] CLASS`, the counterpart
//! of `java`. It loads CLASS from the class path and runs its `main`.
#![forbid(unsafe_code)]
use std::process::ExitCode;
use vm::{ClassPath, DEFAULT_HEAP, Kind, Trace, Vm};

const USAGE: &str = "usage: cortado [-cp DIR[:DIR...]] [-XmxSIZE] \
                     [-Xtrace:class,call,layout,heap,vtable,nest] CLASS";

/// `64m`, `512k`, `1g` or a number of bytes, as for `java -Xmx`; at
/// least 64 bytes and at most 4 GB, what a 32-bit offset can address.
fn size(s: &str) -> Option<usize> {
    let (n, unit) = match s.char_indices().last()? {
        (i, 'k' | 'K') => (&s[..i], 1 << 10),
        (i, 'm' | 'M') => (&s[..i], 1 << 20),
        (i, 'g' | 'G') => (&s[..i], 1 << 30),
        _ => (s, 1),
    };
    let bytes = n.parse::<usize>().ok()?.checked_mul(unit)?;
    (64..=1 << 32).contains(&bytes).then_some(bytes)
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut class_path = ".".to_string();
    let mut trace = Trace::default();
    let mut heap = DEFAULT_HEAP;
    let class = loop {
        match args.next().as_deref() {
            Some("-cp" | "-classpath") => match args.next() {
                Some(cp) => class_path = cp,
                None => return usage(),
            },
            Some(a) if a.starts_with("-Xmx") => match size(&a[4..]) {
                Some(n) => heap = n,
                None => return usage(),
            },
            Some(a) if a.starts_with("-Xtrace:") => {
                match Trace::parse(&a["-Xtrace:".len()..]) {
                    Some(t) => trace = t,
                    None => return usage(),
                }
            }
            Some(a) if !a.starts_with('-') => break a.to_string(),
            _ => return usage(),
        }
    };
    // The program's own arguments are ignored: main gets null until
    // cortado has strings (chapter 10).
    let mut vm = Vm::new(ClassPath::parse(&class_path), trace, heap);
    let result = vm.run_main(&class.replace('.', "/"));
    if let Err(e) = &result {
        eprintln!("cortado: {e}");
        if let Kind::Exception(..) = e.kind {
            eprintln!("cortado: stopped: exceptions arrive in chapter 7");
        }
    }
    if trace.heap {
        eprintln!("{}", vm.heap_report());
    }
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

//! cortado, the launcher: `cortado [-cp DIR:DIR] [-Xtrace:class,call]
//! CLASS`, the counterpart of `java`. It loads CLASS from the class path
//! and runs its `main`.
#![forbid(unsafe_code)]
use std::process::ExitCode;
use vm::{ClassPath, Kind, Trace, Vm};

const USAGE: &str = "usage: cortado [-cp DIR[:DIR...]] \
                     [-Xtrace:class,call] CLASS";

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut class_path = ".".to_string();
    let mut trace = Trace::default();
    let class = loop {
        match args.next().as_deref() {
            Some("-cp" | "-classpath") => match args.next() {
                Some(cp) => class_path = cp,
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
    // cortado has arrays and strings.
    let mut vm = Vm::new(ClassPath::parse(&class_path), trace);
    match vm.run_main(&class.replace('.', "/")) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("cortado: {e}");
            if let Kind::Exception(..) = e.kind {
                eprintln!("cortado: stopped: exceptions arrive in chapter 7");
            }
            ExitCode::FAILURE
        }
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

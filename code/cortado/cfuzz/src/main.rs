//! cfuzz, chapter 19's fuzzer, written for cortado with no fuzzing
//! library. Four targets: `classfile` (the class parser and cjavap's
//! printer), `jimage` (the lib/modules reader), `verify` (class files
//! whose bytecode is mutated, loaded and linked by a VM that has not
//! booted, so the verifier must accept or refuse each without panicking)
//! and `jit` (the same, and every method the verifier accepts goes
//! through chapter 16's template compiler and chapters 17 and 18's
//! optimizing compiler, whose code is not run).
//!
//!   cfuzz fuzz TARGET --seeds S [--seeds S...] [--seconds N] [--out DIR]
//!         [--seed N] [--cp DIR]       fuzz for N seconds (a supervisor
//!                                     process restarts the worker after
//!                                     a crash or a hang)
//!   cfuzz run TARGET [--cp DIR] FILE...    the verdict on each file
//!   cfuzz min TARGET [--cp DIR] IN OUT     the smallest input that fails
//!                                          the same way as IN
//!   cfuzz sample --seeds S --count N --out DIR [--cp DIR] [--seed N]
//!         N class files with mutated code, and cortado's verdict on each
//!         (DIR/cortado.txt), to compare with HotSpot's
//!
//! A seed S is a file, a directory (every file under it), `jrt:MODULE`
//! (every class of a module of lib/modules), `jimage:index` (the real
//! lib/modules' header and index) or `jimage:small` (images made here).
#![deny(unsafe_code)]
mod classmap;
mod coverage;
mod engine;
mod imagegen;
mod mutate;
mod rng;
mod target;

// cjavap's printer, compiled into the fuzzer so that the classfile
// target exercises it too.
#[allow(dead_code)]
#[path = "../../cjavap/src/attrs.rs"]
mod attrs;
#[allow(dead_code)]
#[path = "../../cjavap/src/out.rs"]
mod out;
#[allow(dead_code)]
#[path = "../../cjavap/src/print.rs"]
mod print;
#[allow(dead_code)]
#[path = "../../cjavap/src/signature.rs"]
mod signature;

use std::process::ExitCode;
use target::Which;

/// The command line, for every subcommand.
#[derive(Debug, Clone, Default)]
pub struct Opts {
    pub target: Option<Which>,
    pub seeds: Vec<String>,
    pub seconds: u64,
    pub out: String,
    pub seed: u64,
    pub cp: String,
    pub count: usize,
    pub files: Vec<String>,
}

fn parse(args: &[String]) -> Option<Opts> {
    let mut o = Opts {
        seconds: 60,
        out: "out".to_string(),
        cp: ".".to_string(),
        count: 1000,
        ..Opts::default()
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--seeds" => o.seeds.push(it.next()?.clone()),
            "--seconds" => o.seconds = it.next()?.parse().ok()?,
            "--out" => o.out = it.next()?.clone(),
            "--seed" => o.seed = it.next()?.parse().ok()?,
            "--cp" => o.cp = it.next()?.clone(),
            "--count" => o.count = it.next()?.parse().ok()?,
            s if o.target.is_none() && Which::parse(s).is_some() => {
                o.target = Which::parse(s);
            }
            s if !s.starts_with("--") => o.files.push(s.to_string()),
            _ => return None,
        }
    }
    Some(o)
}

const USAGE: &str = "usage: cfuzz fuzz|worker|run|min|sample \
                     classfile|jimage|verify|jit [--seeds S]... [--seconds N] \
                     [--out DIR] [--seed N] [--cp DIR] [--count N] [FILE...]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((cmd, rest)) = args.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let Some(o) = parse(rest) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let r = match cmd.as_str() {
        "fuzz" => engine::supervise(&o),
        "worker" => engine::worker(&o),
        "run" => engine::run(&o),
        "min" => engine::minimize(&o),
        "sample" => engine::sample(&o),
        _ => Err(USAGE.to_string()),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("cfuzz: {e}");
            ExitCode::FAILURE
        }
    }
}

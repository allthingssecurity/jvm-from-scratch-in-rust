//! The fuzzing loop. A supervisor process starts a worker process (this
//! same program, `cfuzz worker`), reads its one-line reports, and starts
//! it again when it dies: a Rust panic is caught inside the worker, but a
//! stack overflow, a failed allocation or an abort ends the process, and
//! a hang never reports again. Before each input the worker writes it to
//! OUT/cur.bin, so that whatever ends the process, the input that did it
//! is on disk.
use crate::Opts;
use crate::classmap;
use crate::coverage;
use crate::imagegen;
use crate::mutate;
use crate::rng::Rng;
use crate::target::{self, Which};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::FileExt;
use std::os::unix::process::ExitStatusExt;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

type R<T> = Result<T, String>;

fn io<E: std::fmt::Display>(
    what: impl std::fmt::Display,
) -> impl Fn(E) -> String {
    move |e| format!("{what}: {e}")
}

/// Every file under `dir`, sorted, so that a run is repeatable.
fn walk(dir: &Path, v: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk(&p, v);
        } else {
            v.push(p);
        }
    }
}

/// The seeds the options name, as bytes.
pub fn seeds(o: &Opts) -> R<Vec<Vec<u8>>> {
    let mut v = Vec::new();
    for s in &o.seeds {
        if let Some(module) = s.strip_prefix("jrt:") {
            let m = target::modules();
            let image = jimage::Image::open(&m).map_err(io(m.display()))?;
            let prefix = format!("/{module}/");
            for (name, l) in image.entries().map_err(io("lib/modules"))? {
                if name.starts_with(&prefix) && name.ends_with(".class") {
                    v.push(image.resource(&l).map_err(io(&name))?);
                }
            }
        } else if s == "jimage:index" {
            // The header, the index, and the first 64 KB of resources.
            let m = target::modules();
            let image = jimage::Image::open(&m).map_err(io(m.display()))?;
            let n = image.header.index_size() + (64 << 10);
            let mut f = File::open(&m).map_err(io(m.display()))?;
            let mut b = vec![0; n as usize];
            f.read_exact(&mut b).map_err(io(m.display()))?;
            v.push(b);
        } else if s == "jimage:small" {
            v.extend(imagegen::seeds());
        } else {
            let p = Path::new(s);
            let mut files = Vec::new();
            if p.is_dir() {
                walk(p, &mut files);
            } else {
                files.push(p.to_path_buf());
            }
            for f in files {
                v.push(fs::read(&f).map_err(io(f.display()))?);
            }
        }
    }
    Ok(v)
}

thread_local! {
    /// The last panic's place and message, set by the hook.
    static PANIC: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Panics are caught and named, not printed.
fn quiet_panics() {
    panic::set_hook(Box::new(|info| {
        let place = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        let p = info.payload();
        let msg = p
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| p.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        let msg: String =
            msg.lines().next().unwrap_or("").chars().take(160).collect();
        PANIC.with(|c| *c.borrow_mut() = Some(format!("panic {place}: {msg}")));
    }));
}

/// A crash's signature: where it happened, numbers taken out, so that one
/// bug found with a thousand inputs counts once.
fn signature(s: &str) -> String {
    target::shape(s)
}

/// FNV-1a, to name saved inputs.
fn fnv(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf2_9ce4_8422_2325, |h, &x| {
        (h ^ u64::from(x)).wrapping_mul(0x100_0000_01b3)
    })
}

enum Runner {
    Classfile,
    Jimage,
    Verify(Box<target::VerifyVm>),
}

impl Runner {
    fn new(o: &Opts) -> R<Runner> {
        Ok(match o.target.ok_or("no target")? {
            Which::Classfile => Runner::Classfile,
            Which::Jimage => Runner::Jimage,
            Which::Verify => {
                Runner::Verify(Box::new(target::VerifyVm::new(&o.cp, false)?))
            }
            Which::Jit => {
                Runner::Verify(Box::new(target::VerifyVm::new(&o.cp, true)?))
            }
        })
    }

    fn run(&mut self, input: &[u8]) -> String {
        match self {
            Runner::Classfile => target::classfile(input),
            Runner::Jimage => target::jimage(input),
            Runner::Verify(v) => v.run(input),
        }
    }

    /// The verdict, or the panic's signature.
    fn try_run(&mut self, input: &[u8]) -> Result<String, String> {
        PANIC.with(|c| *c.borrow_mut() = None);
        match panic::catch_unwind(AssertUnwindSafe(|| self.run(input))) {
            Ok(v) => Ok(v),
            Err(_) => {
                if let Runner::Verify(v) = self {
                    v.renew();
                }
                Err(PANIC.with(|c| c.borrow_mut().take()).unwrap_or_default())
            }
        }
    }
}

/// Where a little-endian image's resources start (header and index),
/// from its header alone: the jimage fuzzer's changes go there.
fn index_size(b: &[u8]) -> usize {
    let w = |i: usize| {
        b.get(i..i + 4)
            .map_or(0, |x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
    };
    let n = 28 + 8 * u64::from(w(16)) + u64::from(w(20)) + u64::from(w(24));
    (n as usize).clamp(28, b.len().max(28))
}

/// The exit status of a worker that ends itself to free its memory.
const RECYCLE: i32 = 75;
/// Its size then: well under fuzz.sh's 2 GB `ulimit -v`.
const RECYCLE_AT: u64 = 1 << 30;

/// This process's virtual size in bytes (the first field of
/// /proc/self/statm, in pages), 0 if unknown.
fn vm_size() -> u64 {
    fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|s| s.split(' ').next()?.parse::<u64>().ok())
        .map_or(0, |pages| pages * 4096)
}

/// The worker: mutate, run, keep what is new; report once a second.
pub fn worker(o: &Opts) -> R<()> {
    quiet_panics();
    let which = o.target.ok_or("no target")?;
    let out = Path::new(&o.out);
    for d in ["corpus", "crashes"] {
        fs::create_dir_all(out.join(d)).map_err(io(out.display()))?;
    }
    let mut corpus = seeds(o)?;
    let mut saved = Vec::new();
    walk(&out.join("corpus"), &mut saved);
    for f in saved {
        corpus.push(fs::read(&f).map_err(io(f.display()))?);
    }
    if corpus.is_empty() {
        return Err("no seeds".to_string());
    }
    let mut runner = Runner::new(o)?;
    let mut cov = coverage::Map::new();
    let cur = File::create(out.join("cur.bin")).map_err(io("cur.bin"))?;
    let mut verdicts: HashSet<String> = HashSet::new();
    let mut crashes: HashSet<String> = HashSet::new();
    let mut maps: Vec<Option<Vec<classmap::CodeAt>>> = Vec::new();
    let mut rng = Rng::new(o.seed);
    let start = Instant::now();
    let deadline = start + Duration::from_secs(o.seconds);
    let mut last = start;
    let mut execs: u64 = 0;
    let crash = |sig: String, input: &[u8], crashes: &mut HashSet<String>| {
        if crashes.insert(signature(&sig)) {
            let f =
                out.join("crashes").join(format!("{:016x}.bin", fnv(input)));
            let _ = fs::write(&f, input);
            println!("CRASH {} {sig}", f.display());
        }
    };
    // The seeds first, as they are.
    for input in corpus.clone() {
        let _ = cur.set_len(0);
        let _ = cur.write_all_at(&input, 0);
        cov.reset();
        match runner.try_run(&input) {
            Ok(v) => {
                verdicts.insert(target::shape(&v));
                cov.novel();
            }
            Err(sig) => crash(sig, &input, &mut crashes),
        }
        execs += 1;
    }
    maps.resize_with(corpus.len(), || None);
    while Instant::now() < deadline {
        for _ in 0..64 {
            let p = rng.below(corpus.len());
            let mut child = corpus[p].clone();
            match which {
                Which::Verify | Which::Jit if !rng.one_in(8) => {
                    if maps[p].is_none() {
                        maps[p] = Some(
                            classmap::code_ranges(&corpus[p])
                                .unwrap_or_default(),
                        );
                    }
                    let map = maps[p].as_deref().unwrap_or(&[]);
                    for _ in 0..1 + rng.below(3) {
                        mutate::code(&mut rng, &mut child, map);
                    }
                }
                Which::Jimage => {
                    // Most changes go to the header and the index.
                    let focus = index_size(&corpus[p]);
                    let other = &corpus[rng.below(corpus.len())];
                    mutate::havoc(
                        &mut rng,
                        &mut child,
                        other,
                        true,
                        Some(focus),
                    );
                }
                _ => {
                    let other = &corpus[rng.below(corpus.len())];
                    mutate::havoc(&mut rng, &mut child, other, false, None);
                }
            }
            let _ = cur.set_len(0);
            let _ = cur.write_all_at(&child, 0);
            cov.reset();
            match runner.try_run(&child) {
                Ok(v) => {
                    let new_edge = cov.novel();
                    let new_verdict = verdicts.insert(target::shape(&v));
                    if (new_edge || new_verdict) && corpus.len() < 200_000 {
                        let f = format!("{:016x}", fnv(&child));
                        let _ = fs::write(out.join("corpus").join(f), &child);
                        corpus.push(child);
                        maps.push(None);
                    }
                }
                Err(sig) => crash(sig, &child, &mut crashes),
            }
            execs += 1;
        }
        if last.elapsed() >= Duration::from_secs(1) {
            last = Instant::now();
            println!(
                "STAT {execs} {} {} {} {}",
                corpus.len(),
                cov.covered(),
                cov.edges(),
                verdicts.len()
            );
            // Since chapter 15 a class is never freed (`&'static`), so
            // every class file the verify and jit targets define stays in
            // memory. A worker that has grown too big ends itself, and
            // the supervisor starts a fresh one: not a crash.
            if vm_size() > RECYCLE_AT {
                let _ = std::io::stdout().flush();
                std::process::exit(RECYCLE);
            }
        }
    }
    println!(
        "STAT {execs} {} {} {} {}",
        corpus.len(),
        cov.covered(),
        cov.edges(),
        verdicts.len()
    );
    println!("DONE");
    Ok(())
}

/// The supervisor: runs workers until the time is up, and sums up.
pub fn supervise(o: &Opts) -> R<()> {
    let which = o.target.ok_or("no target")?;
    let out = PathBuf::from(&o.out);
    fs::create_dir_all(out.join("crashes")).map_err(io(out.display()))?;
    let me = std::env::current_exe().map_err(io("cfuzz"))?;
    let start = Instant::now();
    let end = start + Duration::from_secs(o.seconds);
    let mut total: u64 = 0;
    let mut restarts = 0u64;
    let mut recycled = 0u64;
    let mut crashes: BTreeMap<String, String> = BTreeMap::new();
    let mut stat = String::new();
    while Instant::now() + Duration::from_secs(1) < end {
        let left = (end - Instant::now()).as_secs().max(1);
        let mut args: Vec<String> =
            vec!["worker".into(), format!("{which:?}").to_lowercase()];
        for s in &o.seeds {
            args.extend(["--seeds".into(), s.clone()]);
        }
        args.extend([
            "--seconds".into(),
            left.to_string(),
            "--out".into(),
            o.out.clone(),
            "--seed".into(),
            (o.seed + restarts + recycled).to_string(),
            "--cp".into(),
            o.cp.clone(),
        ]);
        let err =
            File::create(out.join("worker.err")).map_err(io("worker.err"))?;
        let mut child = Command::new(&me)
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(err)
            .spawn()
            .map_err(io("worker"))?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let mut execs = 0;
        let mut hung = false;
        let mut heard = false;
        // Loading every class of java.base takes a while: a minute
        // before the first report, fifteen seconds between the others.
        let mut wait = Duration::from_secs(60);
        loop {
            match rx.recv_timeout(wait) {
                Ok(line) => {
                    heard = true;
                    wait = Duration::from_secs(15);
                    if let Some(s) = line.strip_prefix("STAT ") {
                        execs = s
                            .split(' ')
                            .next()
                            .and_then(|n| n.parse().ok())
                            .unwrap_or(execs);
                        stat = s.to_string();
                    } else if let Some(c) = line.strip_prefix("CRASH ") {
                        let (file, sig) = c.split_once(' ').unwrap_or((c, ""));
                        crashes.entry(signature(sig)).or_insert_with(|| {
                            eprintln!("crash: {sig} ({file})");
                            file.to_string()
                        });
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    hung = true;
                    let _ = child.kill();
                    break;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        let status = child.wait().map_err(io("worker"))?;
        total += execs;
        if !heard && status.code() == Some(1) {
            // The worker could not start (no seeds, no lib/modules).
            let e =
                fs::read_to_string(out.join("worker.err")).unwrap_or_default();
            return Err(e.trim().to_string());
        }
        if !hung && status.code() == Some(RECYCLE) {
            recycled += 1;
            continue;
        }
        if hung || !status.success() {
            restarts += 1;
            let input = fs::read(out.join("cur.bin")).unwrap_or_default();
            let tail =
                fs::read_to_string(out.join("worker.err")).unwrap_or_default();
            let last = tail
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("");
            let sig = if hung {
                "hang: no report for 15 seconds".to_string()
            } else {
                format!(
                    "abort (signal {}): {last}",
                    status.signal().map_or("-".into(), |s| s.to_string())
                )
            };
            let f = out
                .join("crashes")
                .join(format!("{:016x}.bin", fnv(&input)));
            let _ = fs::write(&f, &input);
            // The worker's last words, which a later restart overwrites.
            let from = tail.len().saturating_sub(4096);
            let from = (from..tail.len())
                .find(|&i| tail.is_char_boundary(i))
                .unwrap_or(0);
            let _ = fs::write(f.with_extension("err"), &tail[from..]);
            crashes.entry(signature(&sig)).or_insert_with(|| {
                eprintln!("crash: {sig} ({})", f.display());
                f.display().to_string()
            });
        }
    }
    let secs = start.elapsed().as_secs_f64();
    let s: Vec<&str> = stat.split(' ').collect();
    let at = |i: usize| s.get(i).copied().unwrap_or("?");
    println!(
        "target {which:?}: {total} execs in {secs:.0} s, {:.0} execs/s, \
         {} worker restarts, {} fresh workers for memory",
        total as f64 / secs,
        restarts,
        recycled
    );
    println!(
        "corpus {}, coverage {} of {} edges, {} kinds of verdict",
        at(1),
        at(2),
        at(3),
        at(4)
    );
    println!("unique crashes: {}", crashes.len());
    for (sig, file) in &crashes {
        println!("  {sig}\n    {file}");
    }
    Ok(())
}

/// `cfuzz run`: each file's verdict. A panic is printed as its
/// signature (and the exit status is 3); anything worse ends the process
/// as it would end cortado.
pub fn run(o: &Opts) -> R<()> {
    quiet_panics();
    let mut runner = Runner::new(o)?;
    let mut panicked = false;
    for f in &o.files {
        let b = fs::read(f).map_err(io(f))?;
        match runner.try_run(&b) {
            Ok(v) => println!("{f}: {v}"),
            Err(sig) => {
                println!("{f}: {sig}");
                panicked = true;
            }
        }
    }
    if panicked {
        std::process::exit(3);
    }
    Ok(())
}

/// How an input fails, as seen from outside: the panic's signature, or
/// the signal and the last line on stderr.
fn failure(target: &str, cp: &str, file: &Path) -> String {
    let me = std::env::current_exe().unwrap_or_default();
    let r = Command::new(me)
        .args(["run", target, "--cp", cp])
        .arg(file)
        .output();
    let Ok(r) = r else { return String::new() };
    if r.status.code() == Some(3) {
        let s = String::from_utf8_lossy(&r.stdout);
        let line = s.lines().next().unwrap_or("");
        return signature(line.split_once(": ").map_or(line, |x| x.1));
    }
    if r.status.success() {
        return String::new();
    }
    let e = String::from_utf8_lossy(&r.stderr);
    let last = e.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
    signature(&format!("abort (signal {:?}): {last}", r.status.signal()))
}

/// `cfuzz min`: delta debugging on bytes. Remove chunks, halving their
/// size, then set bytes to zero, keeping each change that fails the same
/// way.
pub fn minimize(o: &Opts) -> R<()> {
    let [input, output] = &o.files[..] else {
        return Err("min needs IN and OUT".into());
    };
    let which = format!("{:?}", o.target.ok_or("no target")?).to_lowercase();
    let tmp = PathBuf::from(format!("{output}.try"));
    let mut best = fs::read(input).map_err(io(input))?;
    let want = failure(&which, &o.cp, Path::new(input));
    if want.is_empty() {
        return Err(format!("{input} does not fail"));
    }
    println!("fails with: {want}");
    let mut tries = 0;
    let same = |b: &[u8], tries: &mut usize| {
        *tries += 1;
        fs::write(&tmp, b).is_ok() && failure(&which, &o.cp, &tmp) == want
    };
    let mut chunk = best.len() / 2;
    while chunk >= 1 {
        let mut i = 0;
        while i + chunk <= best.len() {
            let mut b = best.clone();
            b.drain(i..i + chunk);
            if same(&b, &mut tries) {
                best = b;
            } else {
                i += chunk;
            }
        }
        chunk /= 2;
    }
    for i in 0..best.len() {
        if best[i] != 0 {
            let mut b = best.clone();
            b[i] = 0;
            if same(&b, &mut tries) {
                best = b;
            }
        }
    }
    let _ = fs::remove_file(&tmp);
    fs::write(output, &best).map_err(io(output))?;
    // A class file rarely survives losing a byte, so most of the work is
    // the zeroing: in code, a zero is a nop.
    let original = fs::read(input).map_err(io(input))?;
    let zeroed = if original.len() == best.len() {
        original.iter().zip(&best).filter(|(a, b)| a != b).count()
    } else {
        0
    };
    println!(
        "{} bytes -> {} bytes ({zeroed} set to zero) in {tries} runs: {output}",
        original.len(),
        best.len()
    );
    Ok(())
}

/// `cfuzz sample`: class files with one to three changes to the code of
/// one method each, and cortado's verdict on every one, for HotSpot to
/// judge too.
pub fn sample(o: &Opts) -> R<()> {
    quiet_panics();
    let seeds = seeds(o)?;
    let maps: Vec<_> = seeds
        .iter()
        .map(|s| classmap::code_ranges(s).unwrap_or_default())
        .collect();
    let out = Path::new(&o.out);
    fs::create_dir_all(out).map_err(io(out.display()))?;
    let mut v = target::VerifyVm::new(&o.cp, false)?;
    let mut rng = Rng::new(o.seed);
    let mut verdicts =
        File::create(out.join("cortado.txt")).map_err(io("cortado.txt"))?;
    let mut made = 0;
    while made < o.count {
        let p = rng.below(seeds.len());
        let mut child = seeds[p].clone();
        let mut changed = false;
        // All the changes in one method: HotSpot verifies a class's
        // methods in another order than the file's (it sorts them), so
        // with two broken methods the two JVMs may name different ones.
        let with_code: Vec<_> = maps[p]
            .iter()
            .filter(|m| !m.code.is_empty())
            .cloned()
            .collect();
        if with_code.is_empty() {
            continue;
        }
        let one = [rng.pick(&with_code).clone()];
        for _ in 0..1 + rng.below(3) {
            changed |= mutate::code(&mut rng, &mut child, &one);
        }
        if !changed || child == seeds[p] {
            continue;
        }
        let name = format!("{made:05}");
        fs::write(out.join(format!("{name}.bin")), &child)
            .map_err(io(&name))?;
        let verdict =
            match panic::catch_unwind(AssertUnwindSafe(|| v.run(&child))) {
                Ok(s) => s,
                Err(_) => {
                    v.renew();
                    PANIC.with(|c| c.borrow_mut().take()).unwrap_or_default()
                }
            };
        writeln!(verdicts, "{name} {verdict}").map_err(io("cortado.txt"))?;
        made += 1;
    }
    Ok(())
}

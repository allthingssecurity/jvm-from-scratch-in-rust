//! cortado, the launcher: `cortado [-cp DIR:DIR] [--patch-module
//! java.base=DIR] [-Xmx64m] [-Xtrace:class+load,...] CLASS [ARGS...]`,
//! the counterpart of `java`. It boots java.base (System.initPhase1),
//! loads CLASS from the class path and runs its `main`; the JDK's classes
//! come from lib/modules. `-Xload:FILE` loads and links the classes named
//! in FILE instead, and runs nothing. `-Xverify:none|remote|all` chooses
//! whose classes are verified. `-Xjit` compiles hot methods to x86-64
//! (chapter 16), and `-Xjit:opt` the hottest again with the optimizing
//! JIT (chapter 17); `-Xint`, the default, only interprets. `-jar JAR`
//! runs the jar's Main-Class with the jar as the class path (chapter 20).
#![forbid(unsafe_code)]
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;
use vm::{
    BootPath, ClassPath, DEFAULT_HEAP, DEFAULT_INITIAL, JitOptions, Kind,
    Props, Trace, Verify, Vm,
};

const USAGE: &str = "usage: cortado [-cp DIR[:DIR...]] [-Dname=value] \
                     [--patch-module java.base=DIR[:DIR...]] [-XmsSIZE] \
                     [-XmxSIZE] [-Xgc:stress|verify|stress,verify] \
                     [-Xverify:none|remote|all] [-Xjni:jdk] [-Xjmm:release] \
                     [-Xint | -Xjit[:OPTION[,OPTION...]]] \
                     [-Xtrace:WHAT[,WHAT...]] CLASS [ARGS...] | \
                     -jar JAR [ARGS...] | -Xload:FILE\n\
                     OPTION: threshold=N sync perfmap dump opt opt=N \
                     noinline noosr nopasses noregs\n\
                     WHAT: class+load class+init call layout heap vtable \
                     nest exceptions natives startuptime threads indy \
                     module gc safepoint jit ir metadata";

/// Where cortado finds the JDK, as `java` does from its own path:
/// $JAVA_HOME, else Ubuntu's OpenJDK 21.
fn java_home() -> PathBuf {
    std::env::var_os("JAVA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| "/usr/lib/jvm/java-21-openjdk-amd64".into())
}

fn modules() -> PathBuf {
    java_home().join("lib/modules")
}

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

enum Run {
    Main(String, Vec<String>),
    /// `-jar FILE` (chapter 20).
    Jar(String, Vec<String>),
    Load(String),
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut class_path = ".".to_string();
    let mut patch = String::new();
    let mut trace = Trace::default();
    let mut heap = DEFAULT_HEAP;
    let mut verify = Verify::default();
    let mut defines = Vec::new();
    let mut jdk_libraries = false;
    let mut initial = None;
    let mut stress = false;
    let mut verify_heap = false;
    // Chapter 16: -Xjit compiles hot methods; -Xint (the default) does not.
    let mut jit = None;
    let run = loop {
        match args.next().as_deref() {
            Some("-cp" | "-classpath") => match args.next() {
                Some(cp) => class_path = ClassPath::expand(&cp),
                None => return usage(),
            },
            // Only java.base can be patched: it is the only module the
            // boot loader serves before the module graph (chapter 12).
            Some("--patch-module") => match args.next() {
                Some(p) if p.starts_with("java.base=") => {
                    patch = p["java.base=".len()..].to_string();
                }
                _ => return usage(),
            },
            // A system property, as for `java -Dname=value`.
            Some(a) if a.starts_with("-D") => {
                let (k, v) = a[2..].split_once('=').unwrap_or((&a[2..], ""));
                defines.push((k.to_string(), v.to_string()));
            }
            Some(a) if a.starts_with("-Xmx") => match size(&a[4..]) {
                Some(n) => heap = n,
                None => return usage(),
            },
            Some(a) if a.starts_with("-Xms") => match size(&a[4..]) {
                Some(n) => initial = Some(n),
                None => return usage(),
            },
            // Chapter 13: collect at every GC point, to test the roots;
            // chapter 14: check the heap and the cards around each
            // collection.
            Some(a) if a.starts_with("-Xgc:") => {
                for what in a["-Xgc:".len()..].split(',') {
                    match what {
                        "stress" => stress = true,
                        "verify" => verify_heap = true,
                        _ => return usage(),
                    }
                }
            }
            Some(a) if a.starts_with("-Xtrace:") => {
                match Trace::parse(&a["-Xtrace:".len()..]) {
                    Some(t) => trace = t,
                    None => return usage(),
                }
            }
            Some(a) if a.starts_with("-Xverify:") => {
                match Verify::parse(&a["-Xverify:".len()..]) {
                    Some(v) => verify = v,
                    None => return usage(),
                }
            }
            // Chapter 15's experiment: volatile stores without a fence.
            Some("-Xjmm:release") => vm::WEAK_VOLATILE
                .store(true, std::sync::atomic::Ordering::Relaxed),
            // Chapter 12's experiment: bind the java.base natives cortado
            // has no Rust for to the JDK's own libraries (libzip...).
            Some("-Xjni:jdk") => jdk_libraries = true,
            Some("-Xint") => jit = None,
            Some("-Xjit") => jit = Some(JitOptions::default()),
            Some(a) if a.starts_with("-Xjit:") => {
                match JitOptions::parse(&a["-Xjit:".len()..]) {
                    Some(o) => jit = Some(o),
                    None => return usage(),
                }
            }
            // As `java -jar`: the jar is the whole class path, and its
            // manifest names the main class (chapter 20).
            Some("-jar") => match args.next() {
                Some(jar) => {
                    class_path = jar.clone();
                    break Run::Jar(jar, args.by_ref().collect());
                }
                None => return usage(),
            },
            Some(a) if a.starts_with("-Xload:") => {
                break Run::Load(a["-Xload:".len()..].to_string());
            }
            Some(a) if !a.starts_with('-') => {
                break Run::Main(a.to_string(), args.by_ref().collect());
            }
            _ => return usage(),
        }
    };
    let image = match jimage::Image::open(&modules()) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("cortado: {}: {e}", modules().display());
            return ExitCode::FAILURE;
        }
    };
    let boot = BootPath {
        patch: ClassPath::parse(&patch),
        image: Some(image),
    };
    let mut vm = Vm::new(boot, ClassPath::parse(&class_path), trace, heap);
    vm.set_verify(verify);
    vm.set_jdk_libraries(jdk_libraries);
    vm.set_jit(jit);
    let initial = initial.unwrap_or(DEFAULT_INITIAL.min(heap));
    vm.set_heap(initial, stress, verify_heap);
    let (class, args, jar) = match run {
        Run::Main(c, a) => (c, a, false),
        Run::Jar(j, a) => (j, a, true),
        Run::Load(file) => return load(&mut vm, &file),
    };
    let mut command = vec![class.clone()];
    command.extend(args.iter().cloned());
    vm.set_props(Props {
        java_home: java_home().display().to_string(),
        class_path,
        command: command.join(" "),
        defines,
    });
    let mut t = vm.new_thread();
    // What HotSpot prints when an exception escapes the boot
    // (vm_exit_during_initialization).
    if let Err(e) = vm.boot(&mut t) {
        eprintln!("Error occurred during initialization of VM");
        match e.kind {
            Kind::Thrown(r) => eprint!("{}", vm.stack_trace(r)),
            _ => eprintln!("cortado: {e}"),
        }
        return ExitCode::FAILURE;
    }
    // What the JDK's launcher says when there is no such class. The JDK
    // prints it from LauncherHelper, through a resource bundle that
    // cortado cannot read (chapter 12): cortado says it itself, and
    // leaves the loading to LauncherHelper.
    let name = class.replace('.', "/");
    if !jar && !vm.can_find(&name) {
        eprintln!("Error: Could not find or load main class {class}");
        eprintln!("Caused by: java.lang.ClassNotFoundException: {class}");
        return ExitCode::FAILURE;
    }
    let result = if jar {
        vm.run_jar(&mut t, &class, &args)
    } else {
        vm.run_main(&mut t, &name, &args)
    };
    if trace.heap {
        eprintln!("{}", vm.heap_report());
    }
    if trace.gc {
        eprintln!("{}", vm.gc_report());
    }
    if trace.indy {
        eprintln!("{}", vm.intrinsic_report());
    }
    if trace.jit {
        vm::trace_jit(vm.jit_report());
    }
    if trace.metadata {
        eprintln!("{}", vm.metadata_report());
    }
    match result {
        Ok(status) => ExitCode::from(status as u8),
        // Something cortado does not implement yet.
        Err(e) => {
            eprintln!("cortado: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `-Xload:FILE`: load, then link, every class named in FILE (one per
/// line, `java.lang.String` or `java/lang/String`), and say how long
/// each phase took.
fn load(vm: &mut Vm, file: &str) -> ExitCode {
    let names: Vec<String> = match std::fs::read_to_string(file) {
        Ok(s) => s
            .lines()
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect(),
        Err(e) => {
            eprintln!("cortado: {file}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let start = Instant::now();
    let (loaded, linked, load_time) = vm.load_all(&names);
    let all = start.elapsed();
    if vm.trace.metadata {
        eprintln!("{}", vm.metadata_report());
    }
    println!(
        "{} named, {loaded} loaded, {linked} linked, {} classes in all",
        names.len(),
        vm.class_count()
    );
    let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
    println!(
        "load {:.1} ms, link {:.1} ms",
        ms(load_time),
        ms(all - load_time)
    );
    if loaded == names.len() && linked == loaded {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

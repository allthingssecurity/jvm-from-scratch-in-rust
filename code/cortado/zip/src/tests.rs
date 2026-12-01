//! The zip crate against the JDK's zlib: every vector in vectors.rs was
//! made by Deflater, JarOutputStream, CRC32 and Adler32 on HotSpot
//! (code/ch20-spring/vectors.sh).
use crate::vectors::*;
use crate::{Archive, Inflater, adler32, crc32, inflate_raw};

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

/// GenVectors.text and noise, in Rust.
const WORDS: [&str; 32] = [
    "the", "jar", "class", "loader", "inflate", "spring", "tomcat", "java",
    "virtual", "machine", "heap", "thread", "native", "method", "bytecode",
    "verifier", "stack", "frame", "object", "array", "string", "module",
    "boot", "zip", "entry", "socket", "epoll", "buffer", "channel", "request",
    "lambda", "answer\n",
];

fn lcg(seed: &mut u64) -> u64 {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *seed
}

fn text(mut seed: u64, n: usize) -> Vec<u8> {
    let mut s = String::new();
    while s.len() < n {
        s.push_str(WORDS[(lcg(&mut seed) >> 59) as usize]);
        s.push(' ');
    }
    s.truncate(n);
    s.into_bytes()
}

fn noise(mut seed: u64, n: usize) -> Vec<u8> {
    (0..n).map(|_| (lcg(&mut seed) >> 56) as u8).collect()
}

/// (name, stream, raw?, plain text, Adler-32 the JDK reported)
type Stream = (&'static str, Vec<u8>, bool, Vec<u8>, u32);

fn streams() -> Vec<Stream> {
    let mut run = vec![b'a'; 70000];
    run.truncate(RUN_LEN);
    vec![
        (
            "HELLO",
            unhex(HELLO),
            false,
            b"hello, cortado\n".to_vec(),
            HELLO_ADLER,
        ),
        ("EMPTY_RAW", unhex(EMPTY_RAW), true, vec![], EMPTY_RAW_ADLER),
        (
            "EMPTY_ZLIB",
            unhex(EMPTY_ZLIB),
            false,
            vec![],
            EMPTY_ZLIB_ADLER,
        ),
        ("TEXT_1", unhex(TEXT_1), true, text(1, 2000), TEXT_1_ADLER),
        ("TEXT_6", unhex(TEXT_6), true, text(1, 2000), TEXT_6_ADLER),
        ("TEXT_9", unhex(TEXT_9), false, text(1, 2000), TEXT_9_ADLER),
        (
            "TEXT_HUFF",
            unhex(TEXT_HUFF),
            true,
            text(1, 2000),
            TEXT_HUFF_ADLER,
        ),
        (
            "TEXT_FILTERED",
            unhex(TEXT_FILTERED),
            true,
            text(1, 2000),
            TEXT_FILTERED_ADLER,
        ),
        ("BIG", unhex(BIG), true, text(2, 40000), BIG_ADLER),
        (
            "NOISE_0",
            unhex(NOISE_0),
            true,
            noise(3, 3000),
            NOISE_0_ADLER,
        ),
        (
            "NOISE_6",
            unhex(NOISE_6),
            false,
            noise(3, 3000),
            NOISE_6_ADLER,
        ),
        ("RUN", unhex(RUN), true, run, RUN_ADLER),
    ]
}

/// Inflates in pieces of `inp` input and `outp` output bytes, the way
/// InflaterInputStream drives the native; returns the output and the
/// input used.
fn pieces(z: &[u8], raw: bool, inp: usize, outp: usize) -> (Vec<u8>, usize) {
    let mut inf = Inflater::new(raw);
    let (mut out, mut used) = (Vec::new(), 0);
    let mut buf = vec![0u8; outp];
    let mut input: &[u8] = &[];
    for _ in 0..10_000_000 {
        if input.is_empty() {
            let to = (used + inp).min(z.len());
            input = &z[used..to];
        }
        let p = inf.inflate(input, &mut buf).unwrap();
        out.extend_from_slice(&buf[..p.written]);
        used += p.read;
        input = &input[p.read..];
        if p.finished {
            return (out, used);
        }
    }
    panic!("no progress");
}

#[test]
fn the_jdks_streams_inflate_in_one_call() {
    for (name, z, raw, plain, adler) in streams() {
        let mut inf = Inflater::new(raw);
        let mut out = vec![0u8; plain.len() + 10];
        let p = inf.inflate(&z, &mut out).unwrap();
        assert!(p.finished, "{name}");
        assert_eq!((p.read, p.written), (z.len(), plain.len()), "{name}");
        assert!(out[..p.written] == plain[..], "{name}");
        assert_eq!(inf.adler(), adler, "{name}: getAdler");
    }
    assert_eq!(crc32(&text(2, 40000)), BIG_CRC);
    assert_eq!(crc32(&text(1, 2000)), TEXT_6_CRC);
}

#[test]
fn any_split_of_input_and_output_gives_the_same_bytes() {
    for (name, z, raw, plain, _) in streams() {
        for (i, o) in [(1, 1), (3, 7), (13, 300), (4096, 1), (1, 70001)] {
            if plain.len() > 5000 && (i, o) == (1, 1) {
                continue; // a few million calls: covered by the small ones
            }
            let (out, used) = pieces(&z, raw, i, o);
            assert!(out == plain, "{name} in pieces {i}, {o}");
            assert_eq!(used, z.len(), "{name} in pieces {i}, {o}");
        }
    }
}

#[test]
fn bytes_after_the_stream_are_left_for_the_caller() {
    // ZipInputStream and GZIPInputStream read on from getRemaining().
    for (name, mut z, raw, plain, _) in streams() {
        let n = z.len();
        z.extend_from_slice(b"TRAILER");
        let mut inf = Inflater::new(raw);
        let mut out = vec![0u8; plain.len() + 10];
        let p = inf.inflate(&z, &mut out).unwrap();
        assert!(p.finished && p.read == n, "{name}: read {}", p.read);
    }
}

#[test]
fn a_preset_dictionary_is_asked_for_and_checked() {
    let z = unhex(DICT_STREAM);
    let mut inf = Inflater::new(false);
    let mut out = vec![0u8; 1000];
    let p = inf.inflate(&z, &mut out).unwrap();
    assert!(p.need_dict && p.written == 0);
    assert_eq!(inf.adler(), DICT_ID);
    assert_eq!(adler32(DICT.as_bytes()), DICT_ID);
    assert!(inf.set_dictionary(b"wrong").is_err());
    inf.set_dictionary(DICT.as_bytes()).unwrap();
    let q = inf.inflate(&z[p.read..], &mut out).unwrap();
    assert!(q.finished);
    assert_eq!(out[..q.written], text(4, 500)[..]);
    assert_eq!(crc32(&out[..q.written]), DICT_STREAM_CRC);
}

#[test]
fn broken_streams_fail_with_zlibs_messages() {
    for (bytes, raw, msg) in [
        (BAD_TYPE, true, BAD_TYPE_MSG),
        (BAD_HEADER, false, BAD_HEADER_MSG),
        (TOO_FAR, true, TOO_FAR_MSG),
        (BAD_CHECK, false, BAD_CHECK_MSG),
        (BAD_STORED, true, BAD_STORED_MSG),
    ] {
        let mut inf = Inflater::new(raw);
        let r = inf.inflate(&unhex(bytes), &mut [0u8; 1000]);
        assert_eq!(r.map_err(|e| e.what).err().as_deref(), Some(msg));
        // And it stays broken, as zlib's BAD state does.
        assert!(inf.inflate(&[], &mut [0u8; 10]).is_err());
    }
}

#[test]
fn checksums_match_the_jdks() {
    assert_eq!(crc32(b"hello, cortado\n"), CRC_HELLO);
    assert_eq!(adler32(b"hello, cortado\n"), ADLER_HELLO);
    let big = text(2, 40000);
    assert_eq!(adler32(&big), ADLER_BIG);
    assert_eq!(adler32(&noise(3, 3000)), ADLER_NOISE);
    // Piece by piece, as CRC32.update(byte[], off, len) calls go.
    let mut c = crate::Crc32::default();
    let mut a = crate::Adler32::default();
    for piece in big.chunks(7777) {
        c = crate::Crc32::from(c.value());
        c.update(piece);
        a.update(piece);
    }
    assert_eq!((c.value(), a.value()), (CRC_BIG, ADLER_BIG));
    assert_eq!(crc32(&[]), 0);
    assert_eq!(adler32(&[]), 1);
}

#[test]
fn a_jar_from_jaroutputstream_reads_back() {
    let jar = Archive::new(unhex(JAR)).unwrap();
    let names: Vec<&str> = jar.entries().iter().map(|e| &e.name[..]).collect();
    assert_eq!(names.join(" "), JAR_NAMES);
    let read = |n: &str| jar.read(jar.find(n).unwrap()).unwrap();
    assert_eq!(read("a/text.txt"), text(5, 3000));
    assert_eq!(read("b/noise.bin"), noise(6, 500));
    assert_eq!(jar.find("b/noise.bin").unwrap().method, 0);
    assert!(read("dir/").is_empty() && read("empty.txt").is_empty());
    assert_eq!(crc32(&read("META-INF/MANIFEST.MF")), JAR_MANIFEST_CRC);
    assert!(jar.find("nope").is_none());
}

#[test]
fn a_jar_on_disk_reads_as_in_memory() {
    // Chapter 20: a jar on disk keeps only its directory in memory.
    let bytes = unhex(JAR);
    let name = format!("cortado-zip-{}.jar", std::process::id());
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, &bytes).unwrap();
    let disk = Archive::open(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let memory = Archive::new(bytes).unwrap();
    assert_eq!(disk.entries(), memory.entries());
    assert_eq!(disk.held_bytes(), 0);
    for e in memory.entries() {
        assert_eq!(disk.read(e).unwrap(), memory.read(e).unwrap());
    }
}

#[test]
fn damaged_input_is_an_error_not_a_panic() {
    // Flip bytes, truncate, splice: every result must be Ok or Err.
    let mut seed = 7u64;
    let jar = unhex(JAR);
    let all: Vec<(Vec<u8>, bool)> =
        streams().into_iter().map(|s| (s.1, s.2)).collect();
    for round in 0..3000 {
        let r = lcg(&mut seed);
        let (mut z, raw) = if round % 3 == 0 {
            (jar.clone(), true)
        } else {
            all[(r % all.len() as u64) as usize].clone()
        };
        if z.is_empty() {
            continue;
        }
        for _ in 0..1 + (r >> 60) {
            let at = (lcg(&mut seed) % z.len() as u64) as usize;
            z[at] ^= 1 << (lcg(&mut seed) % 8);
        }
        if r & 1 == 0 {
            z.truncate((lcg(&mut seed) % z.len() as u64) as usize);
        }
        if round % 3 == 0 {
            if let Ok(a) = Archive::new(z) {
                for e in a.entries() {
                    let _ = a.read(e);
                }
            }
        } else {
            let _ = inflate_raw(&z, 100_000);
            let mut inf = Inflater::new(raw);
            let mut out = [0u8; 333];
            let mut input = &z[..];
            for _ in 0..1000 {
                match inf.inflate(input, &mut out) {
                    Ok(p) if !p.finished && !p.need_dict => {
                        input = &input[p.read..];
                    }
                    _ => break,
                }
            }
        }
    }
    assert!(Archive::new(vec![0; 21]).is_err());
    assert!(Archive::new(b"PK\x05\x06".repeat(10)).is_err());
}

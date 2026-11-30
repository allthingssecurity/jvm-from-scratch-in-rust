//! Tests on images built here, so they need no JDK. The real lib/modules
//! is read by code/ch08-loading/jimage.sh.
use super::*;

/// The parts of `/module/parent/base.extension`.
fn split(name: &str) -> (&str, &str, &str, &str) {
    let rest = name.strip_prefix('/').unwrap_or(name);
    let (module, rest) = rest.split_once('/').unwrap_or(("", rest));
    let (parent, file) = rest.rsplit_once('/').unwrap_or(("", rest));
    let (base, ext) = file.rsplit_once('.').unwrap_or((file, ""));
    (module, parent, base, ext)
}

/// Writes an image of these resources the way the JDK's jlink does: a
/// string table that starts with the empty string, attribute streams, and
/// a perfect hash where colliding names get a seed of their own.
fn image(resources: &[(&str, &[u8])], big: bool) -> Vec<u8> {
    let mut strings = vec![0u8];
    let mut intern = |s: &str| -> u64 {
        if s.is_empty() {
            return 0;
        }
        let at = strings.len() as u64;
        strings.extend(s.as_bytes());
        strings.push(0);
        at
    };
    // Offset 0 of the location data means "no location": start with an
    // empty stream.
    let mut locations = vec![0u8];
    let mut data = Vec::new();
    let mut offsets = Vec::new();
    for (name, bytes) in resources {
        let (m, p, b, e) = split(name);
        let attrs = [
            (1, intern(m)),
            (2, intern(p)),
            (3, intern(b)),
            (4, intern(e)),
            (5, data.len() as u64),
            (7, bytes.len() as u64),
        ];
        offsets.push(locations.len() as u32);
        for (kind, v) in attrs.into_iter().filter(|a| a.1 != 0 || a.0 == 7) {
            let n = (8 - v.leading_zeros() as usize / 8).max(1);
            locations.push((kind << 3) | (n as u8 - 1));
            locations.extend(&v.to_be_bytes()[8 - n..]);
        }
        locations.push(0);
        data.extend(*bytes);
    }
    let n = resources.len() as u32;
    let mut redirect = vec![0i32; n as usize];
    let mut slot: Vec<Option<usize>> = vec![None; n as usize];
    let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); n as usize];
    for (i, (name, _)) in resources.iter().enumerate() {
        buckets[(hash(name, HASH_MULTIPLIER) % n) as usize].push(i);
    }
    let mut order: Vec<usize> = (0..n as usize).collect();
    order.sort_by_key(|&b| std::cmp::Reverse(buckets[b].len()));
    for b in order {
        match buckets[b].len() {
            0 => {}
            1 => {
                let free = slot.iter().position(Option::is_none).unwrap();
                slot[free] = Some(buckets[b][0]);
                redirect[b] = -1 - free as i32;
            }
            _ => {
                for seed in 1.. {
                    let at: Vec<usize> = buckets[b]
                        .iter()
                        .map(|&i| (hash(resources[i].0, seed) % n) as usize)
                        .collect();
                    let mut sorted = at.clone();
                    sorted.sort();
                    sorted.dedup();
                    if sorted.len() == at.len()
                        && at.iter().all(|&s| slot[s].is_none())
                    {
                        for (&s, &i) in at.iter().zip(&buckets[b]) {
                            slot[s] = Some(i);
                        }
                        redirect[b] = seed as i32;
                        break;
                    }
                }
            }
        }
    }
    let word = |v: u32| {
        if big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let mut out = Vec::new();
    let header = [
        MAGIC,
        1 << 16,
        0,
        n,
        n,
        locations.len() as u32,
        strings.len() as u32,
    ];
    header.iter().for_each(|&v| out.extend(word(v)));
    redirect.iter().for_each(|&r| out.extend(word(r as u32)));
    slot.iter()
        .for_each(|s| out.extend(word(s.map_or(0, |i| offsets[i]))));
    out.extend(&locations);
    out.extend(&strings);
    out.extend(&data);
    out
}

const RESOURCES: [(&str, &[u8]); 6] = [
    (
        "/java.base/java/lang/Object.class",
        b"\xca\xfe\xba\xbe object",
    ),
    (
        "/java.base/java/lang/String.class",
        b"\xca\xfe\xba\xbe string",
    ),
    ("/java.base/module-info.class", b"module"),
    ("/m/a/b/C.class", b""),
    ("/m/a/b/README", b"no extension"),
    ("/packages/java.lang/java.base", b"\0\0\0\0\0\0\0\x07"),
];

#[test]
fn finds_every_resource_in_either_byte_order() {
    for big in [false, true] {
        let img = Image::from_bytes(image(&RESOURCES, big)).unwrap();
        assert_eq!(img.header.big_endian, big);
        for (name, bytes) in RESOURCES {
            let l = img.find(name).unwrap().expect(name);
            assert_eq!(img.resource(&l).unwrap(), bytes, "{name}");
        }
        for missing in ["", "/java.base/java/lang/Objec.class", "/x"] {
            assert_eq!(img.find(missing).unwrap(), None);
        }
        let mut names: Vec<String> =
            img.entries().unwrap().into_iter().map(|e| e.0).collect();
        names.sort();
        let mut want: Vec<&str> = RESOURCES.iter().map(|r| r.0).collect();
        want.sort();
        assert_eq!(names, want);
    }
}

#[test]
fn a_bad_header_is_an_error() {
    let good = image(&RESOURCES, false);
    let mut b = good.clone();
    b[0] = 0;
    let e = Image::from_bytes(b).err().unwrap();
    assert_eq!(e, Error::new(0, Reason::BadMagic(0xcafe_da00)));
    let mut b = good.clone();
    b[6] = 2; // major version 2
    let e = Image::from_bytes(b).err().unwrap();
    let r = Reason::UnsupportedVersion { major: 2, minor: 0 };
    assert_eq!(e, Error::new(4, r));
}

#[test]
fn every_truncation_is_an_error() {
    let good = image(&RESOURCES, false);
    let index = Image::from_bytes(good.clone()).unwrap().header.index_size();
    for n in 0..good.len() {
        match Image::from_bytes(good[..n].to_vec()) {
            Err(e) => {
                assert!(n < index as usize, "{n}: {e}");
                assert!(matches!(e.reason, Reason::Truncated { .. }));
            }
            // The index is all there; some resources are not.
            Ok(img) => {
                let l = img.find(RESOURCES[1].0).unwrap().unwrap();
                let end = index + l.offset + l.uncompressed;
                assert_eq!(img.resource(&l).is_ok(), end <= n as u64, "{n}");
            }
        }
    }
}

/// Whatever byte of the image is wrong, reading it returns, with an error
/// or with wrong data, and never panics.
#[test]
fn no_corruption_makes_it_panic() {
    let good = image(&RESOURCES, false);
    for i in 0..good.len() {
        for v in [0x00, 0x01, 0x7f, 0x80, 0xff] {
            let mut b = good.clone();
            b[i] = v;
            let Ok(img) = Image::from_bytes(b) else {
                continue;
            };
            for (name, _) in RESOURCES {
                if let Ok(Some(l)) = img.find(name) {
                    let _ = img.resource(&l);
                }
            }
            let _ = img.entries();
            for k in 0..=img.header.table_length {
                let _ = img.location(img.attribute_offset(k));
            }
        }
    }
}

#[test]
fn names_are_hashed_as_modified_utf8() {
    // U+0000 is C0 80 in modified UTF-8; U+00E9 is C3 A9.
    let step = |h: u32, b: u32| h.wrapping_mul(HASH_MULTIPLIER) ^ b;
    let h0 = step(step(HASH_MULTIPLIER, 0xc0), 0x80) & 0x7fff_ffff;
    assert_eq!(hash("\0", HASH_MULTIPLIER), h0);
    let h1 = step(step(HASH_MULTIPLIER, 0xc3), 0xa9) & 0x7fff_ffff;
    assert_eq!(hash("\u{e9}", HASH_MULTIPLIER), h1);
}
